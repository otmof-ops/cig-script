<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0049: What a run waits for on the disk, and an undoing that is cut short

**Status:** accepted and built, 2026-12-31 (#388: idea I262).

## Context

A script that writes has cig wait for the disk, so that what it did can be undone after a power cut. That is what cig is for, and it isn't up for trade. But how often does it wait? A run with one `burn` asked the disk eleven times to confirm something, one after the other, half a millisecond each on a fast laptop: the record, its folder, the run index, the folder again, the journal's first line, the folder a third time, the entry; at the end the ledger, the record, its folder, the index. A script that reads a table and writes it as JSON spent a third of its time there.

Asking for several files at once from as many threads would have been the easy way out. It's slower: four confirmations took 4.2 ms at once and 1.8 one after the other. So there have to be fewer.

To find out which ones a promise hangs on, we built a check that doesn't believe any argument, ours included (`scripts/power-cut.py`). It records every call of a run that changes a file or a folder, and every call that has the disk confirm something. Then the power goes after each of them. What was confirmed is there. Of what wasn't: nothing, everything, a part. In each of those states, some 300 a script, cig is asked whether it lists the run, whether anything looks edited, whether `cig unburn` puts every file back, and whether the next run goes through.

It was meant to hold what we were about to change. It found what was there already.

## The decision

**1. Five waits go.** The folder is confirmed once, behind the record: by then it holds the journal's name, too. The journal's first line is confirmed with the entry behind it, since nothing happens in between. And the run index isn't confirmed at all. It is a cache of the runs' folders, `cig runs` never believed it alone, and a start now finds what a power cut took from its end: the first look after a boot reads the index's last lines, and the record of each run that they call running. No run outlives a boot. For that cig has to know when the boot was, which it did on Linux, and now does on macOS and Windows.

A run with one burn waits six times, and each burn more is one more.

And where there is a whole folder to confirm, as when `fs.rm` keeps a copy of it, the system is told to begin with all its files before the first is waited for. One `syncfs` would be faster still, but it waits for whatever anybody has written to that file system.

**2. An `unburn` that is cut short is gone on with.** Ctrl-C in the middle of a long `unburn`, a kill or a power cut left a run that only `--force` could finish: files that were back already counted as changed since the run (E704), a file that had been moved back counted as gone (E703), and cig's own marks behind the record's last line counted as tampering (E760). Now it's enough to say `cig unburn` once more. What it finds on its way is held against what a rollback of this journal leaves there, and a change by anybody else is still refused.

**3. A move back is written down before and after.** Every step of a rollback can be done twice, except one kind. Of what a run overwrites or removes, the journal keeps the bytes. Of what it moves it keeps nothing: the file itself has to come home. Done again from its beginning, a rollback clears the way for newer entries first, and that may be the place where the file has come home to:

```
burn {
  fs.mv("folder", "x")
  fs.mv("big.bin", "folder")
}
```

Undone twice, the second time over, `big.bin` goes back, its place is cleared, and with it the user's `folder`. So the journal says "about to go home", with everything newer marked as done and on the disk, and "home", before anything older is touched. Moves that have nothing to do with each other share the two lines. Which moves carry something there is no copy of is followed through the run: a folder that the run made is the run's own, until a file of the user's is moved into it.

**4. A move across disks is all or nothing.** `rename` can't cross them, so cig copies and removes. It copied to the new place directly. When the disk filled up on the way, the script ended with an error, cig rolled the run back, found half a copy at the new place, took the original away to make room, and moved the half copy there. The copy is now made under another name beside its place, confirmed, and put in the place in one step. Only then does the original go. A copy that fails is a move that never happened.

**5. Nothing is marked that the disk didn't confirm.** The rollback of `old.txt` confirmed the folder `""` before it marked the file as restored. `Path::parent` says that of a name without a folder, opening it fails, and the failure counted as "no such folder". The folder is `.`. And where the disk refuses, the entry keeps no mark, so that the next `cig unburn` does it again.

## What was wrong, and since when

| | since | what it took |
|---|---|---|
| A move to another disk that fills up destroys the original | the first `fs.mv` across disks; seen in 1.20.0 | a full disk |
| A rollback says "restored" before the disk has the folder | every release | a power cut within seconds of a failed run or an `unburn`, and a path without a folder |
| A folder that `unburn` puts back isn't confirmed at all | every release | a power cut within seconds: empty files under the right names |
| An `unburn` that was cut short needs `--force` | every release | Ctrl-C at the wrong moment |
| `--force` then may take away a file that had come home | every release | that, and a move into a place that another file had left |
| `cig unburn` refuses a run that moved a file into a folder and then the folder | every release | nothing else |
| A journal keeps half a line when the disk is full | every release | a full disk in the middle of a run |

## What it gives

| a script that | waits for the disk | time |
|---|---:|---:|
| writes one new file | 11 → 6 | 8.1 → 6.8 ms |
| writes over a file | 13 → 8 | 11.6 → 8.2 ms |
| does both | 14 → 9 | 12.4 → 9.4 ms |
| writes over ten files, a `burn` each | 22 → 17 | 21.5 → 16.8 ms |
| writes one and fails | 12 → 8 | 15.5 → 14.1 ms |
| removes a folder of 2,000 small files | | 6,085 → 545 ms |

Medians of forty runs each in random order (the folder: five), whole runs from start to end, on ext4 on the NVMe disk of a laptop that was busy with other work. A script that writes nothing takes 1.3 ms.

The folder has a reason of its own. `fs.rm` keeps a copy of what it removes, and each of the 2,000 files had the disk write and confirm it alone. Now the system is told to begin with all of them, and then each is waited for. An `unburn` that brings the folder back confirms it in the same way, which it didn't at all before: 590 ms instead of 95.

An `unburn` waits two times more than before for its first line and its end, and twice for each group of moves.

## What we tried

- **All confirmations of a step at once, from threads:** 2.4 times slower, as above.
- **Knowing by a file's number whether a move was undone.** A file keeps its number when it is moved. But a file that is restored on its way gets a new one, and then a move that was still to be done read as done. The numbers now only explain to `unburn` why a path looks different. What is done stands in the journal.
- **Looking at what lies where, and nothing else.** That's what a first version did. A script by lot had it delete a folder within the first eight.
- **Taking a folder that the run made for the run's own.** A file of the user's may have been moved into it since. The next version lost one.
- **Skipping what is put back in a place that something older holds by now.** One time in 2,000 it held the only copy of a folder that goes home later.

## What is left

- The state that a burn has kept of a small file isn't confirmed before the burn: those are gathered, for 10 milliseconds or 64 of them at the most (docs/BURN.md, "The group sync"). A power cut in that window has `unburn` refuse that one file (E703). If small files were kept in the journal's own line, they'd be on the disk with it, and two more waits would go.
- Where folders are moved into each other, a second `unburn` may still ask for `--force`. It ends right there, too.

## Checks

`src/burn/journal/cuts.rs` ends the process at each step of a rollback, for fixed runs and for runs by lot, and has the next one finish it, which is cut short in its turn. 6,000 runs by lot went through before this was merged, and each of the faults above is a fixed one now. `scripts/power-cut.py` does the same with the power: twelve fixed runs and undoings and any number by lot, some 300 states each. In 60 of them we cut the power 31,579 times and got 22,782 different states, every one as promised. CI runs both.
