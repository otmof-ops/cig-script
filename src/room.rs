// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! How much memory there is: for a compiler beside a run (decision 0015, section 5), and for a
//! value that is larger than most ([`has`]).
//!
//! A script may have a container to itself that is hardly larger than it is, and the compiler
//! its run asks for machine code takes as much memory as the script, or more. When a container
//! is full the kernel ends one of its processes, and where the container says so all of them
//! together (`memory.oom.group`, which Kubernetes sets). A script that ran well without a
//! compiler would end because it has one.
//!
//! So whoever starts a compiler that nobody waits for looks here first. Nothing on a run's own
//! way reads any of this.

/// What there is room for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Room {
    /// No compiler.
    None,
    /// One that makes a function at a time. (Only Linux says how much is left.)
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    One,
    /// One that makes as many as there are processors.
    Many,
}

#[cfg(any(test, target_os = "linux"))]
const MB: u64 = 1 << 20;

/// A question takes 9 to 57 MB with one function at a time (seven scripts, 30 December 2026).
/// If there isn't enough for one the compiler is what ends ([`goes_first`]), and the run has
/// lost nothing but the memory it asked with. With less than this that can be too much: with 8
/// a run in a container of 16 MB was ended that comes through without a question.
#[cfg(any(test, target_os = "linux"))]
const LEAST: u64 = 16 * MB;

/// Where all of a container ends when it's full, it has to be enough.
#[cfg(any(test, target_os = "linux"))]
const LEAST_WHERE_ALL_END: u64 = 128 * MB;

/// Six at a time took up to 93 MB for the same questions.
#[cfg(any(test, target_os = "linux"))]
const SIDE_BY_SIDE: u64 = 256 * MB;

/// The room there is now. A system that doesn't say has enough.
pub(crate) fn room() -> Room {
    #[cfg(target_os = "linux")]
    {
        room_by("/proc".as_ref(), "/sys/fs/cgroup".as_ref())
    }
    #[cfg(not(target_os = "linux"))]
    {
        Room::Many
    }
}

/// What a system that doesn't say how much is left is taken to have. No text of this length was
/// ever built there in one go: a buffer that grows has twice as much for a moment.
const UNTOLD: u64 = 8 << 30;

/// So much stays for everything else that the process does.
const SPARE: u64 = 64 << 20;

/// Whether this process may take `bytes` more for one value. Somebody who asks has more than
/// [`crate::value::max_alloc`] in mind, so it's asked a few times in a run at the most.
///
/// It's what could be there at the best, with all that's kept of files gone and what lies in
/// the swap file counted: who is told no here wouldn't have got it.
pub(crate) fn has(bytes: u128) -> bool {
    #[cfg(target_os = "linux")]
    let left = left_by("/proc".as_ref(), "/sys/fs/cgroup".as_ref(), bytes);
    #[cfg(not(target_os = "linux"))]
    let left = UNTOLD;
    bytes.saturating_add(u128::from(SPARE)) <= u128::from(left)
}

/// How much `proc` and `groups` say is left for this process, at the best ([`has`]).
#[cfg(any(test, target_os = "linux"))]
fn left_by(proc: &std::path::Path, groups: &std::path::Path, wanted: u128) -> u64 {
    let known = read(proc.join("meminfo"));
    let kb = |name: &str| named(&known, name).map(|kb| kb.saturating_mul(1024));
    let machine = kb("MemAvailable:").map(|left| left.saturating_add(kb("SwapFree:").unwrap_or(0)));
    let mut left = machine.unwrap_or(UNTOLD);
    // What a shell has set by `ulimit -v` and `ulimit -d`.
    let (limits, own) = (
        read(proc.join("self/limits")),
        read(proc.join("self/status")),
    );
    for (limit, used) in [
        ("Max address space", "VmSize:"),
        ("Max data size", "VmData:"),
    ] {
        let set = limits.lines().find_map(|line| line.strip_prefix(limit));
        let set = set.and_then(|said| number(said.split_whitespace().next()?));
        if let Some(set) = set {
            let used = named(&own, used).unwrap_or(0).saturating_mul(1024);
            left = left.min(set.saturating_sub(used));
        }
    }
    let own = own_group(proc, groups);
    for group in around(&own, groups) {
        let limit = number(&read(group.join("memory.max")));
        let Some((limit, used)) = limit.zip(number(&read(group.join("memory.current")))) else {
            continue;
        };
        let mut here = limit.saturating_sub(used);
        if u128::from(here) < wanted.saturating_add(u128::from(SPARE)) {
            let stat = read(group.join("memory.stat"));
            let files =
                ["inactive_file", "active_file"].map(|name| named(&stat, name).unwrap_or(0));
            here = limit.saturating_sub(used.saturating_sub(files[0].saturating_add(files[1])));
        }
        left = left.min(here);
    }
    left
}

#[cfg(any(test, target_os = "linux"))]
fn read(file: std::path::PathBuf) -> String {
    std::fs::read_to_string(file).unwrap_or_default()
}

#[cfg(any(test, target_os = "linux"))]
fn number(text: &str) -> Option<u64> {
    text.trim().parse::<u64>().ok()
}

/// The number behind a name, in a list of them.
#[cfg(any(test, target_os = "linux"))]
fn named(text: &str, name: &str) -> Option<u64> {
    let mut lines = text.lines().map(str::split_whitespace);
    let line = lines.find_map(|mut words| (words.next()? == name).then_some(words));
    line?.next()?.parse::<u64>().ok()
}

/// The control group that this process is in.
///
/// The second version of control groups has one line, `0::/path/of/the/group`. In a container
/// that is the root of what it sees. One outside of that has `..` in its path, and then only the
/// root is looked at.
#[cfg(any(test, target_os = "linux"))]
fn own_group(proc: &std::path::Path, groups: &std::path::Path) -> std::path::PathBuf {
    let own = read(proc.join("self/cgroup"));
    let own = own.lines().find_map(|line| line.strip_prefix("0::/"));
    let own = own.filter(|path| !path.split('/').any(|part| part == ".."));
    groups.join(own.unwrap_or_default())
}

/// `own` and every group around it, whose limits hold for it too.
#[cfg(any(test, target_os = "linux"))]
fn around<'a>(
    own: &'a std::path::Path,
    groups: &'a std::path::Path,
) -> impl Iterator<Item = &'a std::path::Path> {
    own.ancestors()
        .take_while(move |group| group.starts_with(groups))
}

/// What `proc` and the control groups under `groups` say: the least of what the machine has
/// available and what each group this process is in may still take. A group's files count
/// against its limit too, but those nobody uses go by themselves.
#[cfg(any(test, target_os = "linux"))]
fn room_by(proc: &std::path::Path, groups: &std::path::Path) -> Room {
    let machine = named(&read(proc.join("meminfo")), "MemAvailable:");
    let mut left = machine.map_or(u64::MAX, |kb| kb.saturating_mul(1024));
    let own = own_group(proc, groups);
    let all = || around(&own, groups);
    // Each of these files is some work for the kernel, and a question waits for it. So nobody
    // asks what a group without a limit uses, or for the files of one that has enough left.
    for group in all() {
        let Some(limit) = number(&read(group.join("memory.max"))) else {
            continue;
        };
        let Some(used) = number(&read(group.join("memory.current"))) else {
            continue;
        };
        let mut here = limit.saturating_sub(used);
        if here < SIDE_BY_SIDE {
            let files = named(&read(group.join("memory.stat")), "inactive_file").unwrap_or(0);
            here = limit.saturating_sub(used.saturating_sub(files));
        }
        left = left.min(here);
    }
    // When the machine itself is full, a group without a limit ends as one as well.
    let ends_as_one = |group: &std::path::Path| {
        let one = number(&read(group.join("memory.oom.group")));
        one == Some(1)
    };
    match left {
        left if left < LEAST => Room::None,
        left if left < LEAST_WHERE_ALL_END && all().any(ends_as_one) => Room::None,
        left if left < SIDE_BY_SIDE => Room::One,
        _ => Room::Many,
    }
}

/// When memory runs out the kernel ends this process, and whatever it starts, before any
/// other: nobody waits for its work, and the script beside it goes on without. Anybody may ask
/// for that, and only with rights for the opposite. A system without this has its own ideas.
pub(crate) fn goes_first() {
    #[cfg(target_os = "linux")]
    let _ = std::fs::write("/proc/self/oom_score_adj", "1000");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    /// A machine's `/proc` and its control groups, as files of a folder.
    struct Machine(tempfile::TempDir);

    impl Machine {
        /// So many megabytes are available, and `cgroup` is what the process reads of itself.
        fn new(available: u64, cgroup: &str) -> Machine {
            let machine = Machine(tempfile::tempdir().expect("a folder"));
            let available = available * 1024;
            let said =
                format!("MemTotal: 99999999 kB\nMemFree: 1 kB\nMemAvailable:   {available} kB\n");
            machine.write("proc/meminfo", &said);
            machine.write("proc/self/cgroup", cgroup);
            machine
        }

        fn at(&self, file: &str) -> PathBuf {
            self.0.path().join(file)
        }

        fn write(&self, file: &str, text: &str) {
            let file = self.at(file);
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("makes it");
            std::fs::write(file, text).expect("writes");
        }

        /// A group with a limit, of which so much is used, and so much of that by files, in
        /// megabytes.
        fn group(&self, path: &str, limit: Option<u64>, used: u64, files: u64) {
            let limit = limit.map_or("max".to_string(), |mb| (mb * MB).to_string());
            let base = Path::new("groups").join(path);
            let file = |name: &str| base.join(name).display().to_string();
            self.write(&file("memory.max"), &format!("{limit}\n"));
            self.write(&file("memory.current"), &format!("{}\n", used * MB));
            let stat = format!(
                "anon 5\nfile 7\ninactive_file {}\nactive_file 3\n",
                files * MB
            );
            self.write(&file("memory.stat"), &stat);
        }

        fn room(&self) -> Room {
            room_by(&self.at("proc"), &self.at("groups"))
        }
    }

    #[test]
    fn a_machine_with_no_limits_has_what_is_available() {
        for (available, room) in [
            (15, Room::None),
            (16, Room::One),
            (255, Room::One),
            (256, Room::Many),
            (9000, Room::Many),
        ] {
            assert_eq!(
                Machine::new(available, "0::/\n").room(),
                room,
                "{available} MB"
            );
        }
    }

    #[test]
    fn a_container_has_what_its_limit_leaves() {
        // In its own view its group is the root.
        for (limit, used, files, room) in [
            (Some(64), 50, 0, Room::None),
            (Some(64), 50, 10, Room::One),
            (Some(64), 48, 0, Room::One),
            (Some(300), 20, 0, Room::Many),
            (Some(300), 60, 0, Room::One),
            (Some(300), 60, 30, Room::Many),
            (None, 9000, 0, Room::Many),
            // More than it may have: the kernel is at work on it.
            (Some(64), 70, 0, Room::None),
        ] {
            let machine = Machine::new(9000, "0::/\n");
            machine.group("", limit, used, files);
            let room_ = machine.room();
            assert_eq!(room_, room, "{limit:?} MB, {used} used, {files} by files");
        }
    }

    /// Every group above one holds for it, and the tightest says how much is left.
    #[test]
    fn a_group_inside_others_has_the_least_of_theirs() {
        let machine = Machine::new(9000, "0::/a/b/c\n");
        machine.group("a/b/c", None, 10, 0);
        machine.group("a/b", Some(1000), 10, 0);
        machine.group("a", Some(2000), 10, 0);
        assert_eq!(machine.room(), Room::Many);
        machine.group("a", Some(2000), 1900, 0);
        assert_eq!(machine.room(), Room::One);
        machine.group("a/b/c", Some(20), 10, 0);
        assert_eq!(machine.room(), Room::None);
        // One beside it says nothing about it.
        let machine = Machine::new(9000, "0::/a/b\n");
        machine.group("a/c", Some(1), 1, 0);
        assert_eq!(machine.room(), Room::Many);
    }

    #[test]
    fn where_all_of_a_container_end_together_more_has_to_be_left() {
        for (used, room) in [(300, Room::One), (384, Room::One), (385, Room::None)] {
            let machine = Machine::new(9000, "0::/\n");
            machine.group("", Some(512), used, 0);
            machine.write("groups/memory.oom.group", "1\n");
            assert_eq!(machine.room(), room, "{used} MB used");
            machine.write("groups/memory.oom.group", "0\n");
            assert_ne!(
                machine.room(),
                Room::None,
                "{used} MB used, and one ends alone"
            );
        }
    }

    /// The machine is full, and not one of its groups.
    #[test]
    fn where_a_group_without_a_limit_ends_together_more_has_to_be_left() {
        for (available, room) in [(127, Room::None), (128, Room::One), (256, Room::Many)] {
            let machine = Machine::new(available, "0::/a/b\n");
            machine.group("a/b", None, 10, 0);
            machine.group("a", None, 10, 0);
            assert_ne!(machine.room(), Room::None, "{available} MB, and one ends");
            machine.write("groups/a/memory.oom.group", "1\n");
            assert_eq!(machine.room(), room, "{available} MB, and all of a end");
        }
    }

    /// A kernel without these files, a file that says something else, a group outside of what a
    /// container sees, the first version of control groups: enough, unless the machine says no.
    #[test]
    fn what_nobody_says_is_enough() {
        let nothing = tempfile::tempdir().expect("a folder");
        let (proc, groups) = (nothing.path().join("proc"), nothing.path().join("groups"));
        assert_eq!(room_by(&proc, &groups), Room::Many);
        let machine = Machine::new(9000, "0::/\n");
        machine.write("groups/memory.max", "a lot\n");
        machine.write("groups/memory.current", "\n");
        assert_eq!(machine.room(), Room::Many);
        let machine = Machine::new(9000, "4:memory:/docker/x\n");
        assert_eq!(machine.room(), Room::Many);
        let machine = Machine::new(9000, "0::/../../other\n");
        machine.write("other/memory.max", "1\n");
        machine.write("other/memory.current", "1\n");
        assert_eq!(machine.room(), Room::Many);
        machine.group("", Some(20), 10, 0);
        assert_eq!(
            machine.room(),
            Room::None,
            "and its root holds all the same"
        );
    }

    /// What one large value may take: the machine's memory and its swap file, or what a
    /// container's limit leaves when all that it keeps of files is gone.
    #[test]
    fn a_large_value_gets_what_could_be_there_at_the_best() {
        let left = |machine: &Machine, wanted: u64| {
            let wanted = u128::from(wanted * MB);
            left_by(&machine.at("proc"), &machine.at("groups"), wanted) / MB
        };
        let machine = Machine::new(9000, "0::/\n");
        assert_eq!(left(&machine, 300), 9000);
        let said = "MemAvailable: 1024000 kB\nSwapTotal: 9 kB\nSwapFree: 2048000 kB\n";
        machine.write("proc/meminfo", said);
        assert_eq!(left(&machine, 300), 3000);
        // A shell's own limits.
        let limits = |space: &str, data: &str| {
            let said = format!(
                "Limit                     Soft Limit           Hard Limit           Units     \n\
                 Max cpu time              unlimited            unlimited            seconds   \n\
                 Max data size             {data:<20} unlimited            bytes     \n\
                 Max address space         {space:<20} unlimited            bytes     \n"
            );
            machine.write("proc/self/limits", &said);
        };
        machine.write(
            "proc/self/status",
            "Name: cig\nVmSize: 512000 kB\nVmData: 1024 kB\n",
        );
        limits("2097152000", "unlimited");
        assert_eq!(left(&machine, 300), 1500);
        limits("2097152000", "1048576000");
        assert_eq!(left(&machine, 300), 999);
        limits("unlimited", "unlimited");
        // `Machine::group` says of three bytes more that they're a file's which is in use.
        machine.group("", Some(2000), 1900, 1000);
        assert_eq!(
            left(&machine, 20),
            100,
            "enough without a look at the files"
        );
        assert_eq!(left(&machine, 300), 1100);
        machine.group("", None, 1900, 1000);
        assert_eq!(left(&machine, 300), 3000);
        let nothing = tempfile::tempdir().expect("a folder");
        let nobody_says = left_by(&nothing.path().join("a"), &nothing.path().join("b"), 1);
        assert_eq!(nobody_says, UNTOLD);
        assert!(!has(u128::MAX) && !has(u128::from(u64::MAX)));
    }

    /// The real files, which nobody can say anything about but that they are read.
    #[test]
    fn this_machine_says_something() {
        let _ = room();
    }
}
