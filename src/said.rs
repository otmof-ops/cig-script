// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What a script says: the lines of `exhale` on their way to standard output.
//!
//! Each line is written at once, by a system call of its own, which takes some 300
//! nanoseconds where making the line takes 40. On a terminal that's right. A script
//! that writes a hundred thousand lines into a file or to another program waits for
//! the system most of the time.
//!
//! So a script that says a lot, and not to a terminal, has its lines gathered in a
//! block. Other languages do that, too, and everybody knows the price: what a program
//! said last is gone when it's killed, a line comes late, and what goes to standard
//! error or comes from a child process stands in the wrong place. None of that
//! happens here, by one rule:
//!
//! **The block is written before anything else that somebody outside could see, and no
//! line waits longer than [`LATE`].**
//!
//! - Whoever writes to standard error writes the block first ([`Behind`]), and so does
//!   the crash report.
//! - An effect passes [`Interp::effect`](crate::interp::Interp::effect) or
//!   [`burning`](crate::interp::Interp::burning), and both write the block first: a file
//!   that's written, a child process, a variable of the environment. If the reader has
//!   gone away, the script ends there, and the effect doesn't happen.
//! - Before standard input is read, for somebody who answers, and before a file is, which
//!   may be the one that the lines go to.
//! - At the end of a run, and where a script is dropped in the middle of one.
//! - A thread writes what has waited so long. It's there from the first block on, and no
//!   script that says a hundred lines ever has one.

use std::io::{IsTerminal, Write};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

/// A line waits no longer than this.
const LATE: Duration = Duration::from_millis(5);
/// So many lines within [`SOON`] are a lot, twice in a row.
const MANY: u32 = 64;
const SOON: Duration = Duration::from_millis(2);
/// A block is written when it has so many bytes.
const FULL: usize = 32 * 1024;
/// Fewer lines than this in a block that waited are no reason to have one: each costs
/// more by way of the thread than it did by itself.
const FEW: u32 = 16;

/// Standard output, as a script has it.
pub struct Said(Way);

enum Way {
    /// Each line by itself: so many since then, and since when.
    AtOnce(u32, Option<Instant>),
    /// The same for good: a terminal reads it, or there is no thread to be had.
    Always,
    InBlocks(Arc<Block>),
}

/// The lines that are gathered, for the script and for the thread that sees to it that
/// none waits too long.
struct Block {
    held: Mutex<Held>,
    /// There is a first line, or the script is over.
    news: Condvar,
}

#[derive(Default)]
struct Held {
    bytes: Vec<u8>,
    lines: u32,
    /// When the first of them came.
    since: Option<Instant>,
    /// What went wrong where nobody could be told.
    failed: Option<std::io::Error>,
    /// The last block waited, and had few lines.
    is_slow: bool,
    is_over: bool,
}

/// The block that there is, for those who have to write it first and don't know the
/// script: standard error and the crash report.
static THERE_IS: Mutex<Weak<Block>> = Mutex::new(Weak::new());

/// The panic of somebody else leaves the lines as they were.
fn locked<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Held {
    /// Writes what there is. The lines are gone from here, whatever comes of it.
    fn write(&mut self, to: &mut impl Write) -> std::io::Result<()> {
        if self.bytes.is_empty() {
            return Ok(());
        }
        let wrote = to.write_all(&self.bytes).and_then(|()| to.flush());
        self.bytes.clear();
        self.lines = 0;
        self.since = None;
        wrote
    }
}

impl Block {
    /// A block, and its thread. `None` where there's no thread to be had.
    fn new() -> Option<Arc<Block>> {
        let block = Arc::new(Block {
            held: Mutex::default(),
            news: Condvar::new(),
        });
        let its = Arc::clone(&block);
        std::thread::Builder::new()
            .name("said".into())
            .stack_size(64 * 1024)
            .spawn(move || its.keep())
            .ok()?;
        *locked(&THERE_IS) = Arc::downgrade(&block);
        Some(block)
    }

    /// The thread: writes what has waited for [`LATE`].
    fn keep(&self) {
        let mut held = locked(&self.held);
        while !held.is_over {
            let Some(since) = held.since else {
                held = self.news.wait(held).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            let left = LATE.saturating_sub(since.elapsed());
            if !left.is_zero() {
                drop(held);
                std::thread::sleep(left);
                held = locked(&self.held);
                continue;
            }
            held.is_slow = held.lines < FEW;
            self.write_or_keep_why(&mut held);
        }
    }

    /// For those who can't tell the script what went wrong.
    fn write_or_keep_why(&self, held: &mut Held) {
        if let Err(e) = held.write(&mut std::io::stdout().lock()) {
            held.failed.get_or_insert(e);
        }
    }

    /// Adds a line. Whether lines had better go by themselves again.
    fn add(&self, line: &[u8]) -> std::io::Result<bool> {
        let mut held = locked(&self.held);
        if let Some(e) = held.failed.take() {
            return Err(e);
        }
        if held.bytes.is_empty() {
            held.since = Some(Instant::now());
            self.news.notify_one();
        }
        held.bytes.extend_from_slice(line);
        held.lines += 1;
        if held.bytes.len() >= FULL {
            held.is_slow = false;
            held.write(&mut std::io::stdout().lock())?;
        }
        if held.is_slow {
            held.write(&mut std::io::stdout().lock())?;
        }
        Ok(held.is_slow)
    }

    fn write(&self) -> std::io::Result<()> {
        let mut held = locked(&self.held);
        match held.failed.take() {
            Some(e) => Err(e),
            None => held.write(&mut std::io::stdout().lock()),
        }
    }
}

/// What a script has said so far is written, if anything waits. Where that can't be, the
/// script hears of it at its next line.
pub fn write_it_out() {
    let there_is = locked(&THERE_IS).upgrade();
    if let Some(block) = there_is {
        let mut held = locked(&block.held);
        block.write_or_keep_why(&mut held);
    }
}

impl Said {
    pub fn new() -> Said {
        Said(Way::AtOnce(0, None))
    }

    /// One more line went by itself. Many of them in a short time, to somebody who is no
    /// terminal, and the next ones go into a block.
    fn counts(&mut self) {
        let Way::AtOnce(lines, since) = &mut self.0 else {
            return;
        };
        *lines += 1;
        if *lines < MANY {
            return;
        }
        let now = Instant::now();
        let before = since.replace(now);
        *lines = 0;
        if before.is_some_and(|before| now - before < SOON) {
            self.0 = match std::io::stdout().is_terminal() {
                true => Way::Always,
                false => Block::new().map_or(Way::Always, Way::InBlocks),
            };
        }
    }
}

impl Default for Said {
    fn default() -> Said {
        Said::new()
    }
}

impl Write for Said {
    /// A line: `exhale` writes each as one, with its end.
    fn write(&mut self, line: &[u8]) -> std::io::Result<usize> {
        match &self.0 {
            Way::AtOnce(..) | Way::Always => {
                std::io::stdout().write_all(line)?;
                self.counts();
            }
            Way::InBlocks(block) => {
                if block.add(line)? {
                    self.0 = Way::AtOnce(0, None);
                }
            }
        }
        Ok(line.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match &self.0 {
            Way::InBlocks(block) => block.write(),
            _ => std::io::stdout().flush(),
        }
    }
}

impl Drop for Way {
    fn drop(&mut self) {
        if let Way::InBlocks(block) = self {
            let _ = block.write();
            locked(&block.held).is_over = true;
            block.news.notify_one();
        }
    }
}

/// Standard error, behind all that was said.
pub struct Behind(std::io::Stderr);

impl Behind {
    pub fn new() -> Behind {
        Behind(std::io::stderr())
    }
}

impl Default for Behind {
    fn default() -> Behind {
        Behind::new()
    }
}

impl Write for Behind {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        write_it_out();
        self.0.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}
