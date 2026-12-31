# Burns: effects, modes, the journal and rollback

<p align="center"><img src="assets/burn-model.svg" alt="The burn model" width="820"></p>

The runtime is split into a language, which is pure, and a kernel, which owns
every side effect. This document is the contract for the kernel. The words,
with the manual's name attached (all of them in [LEXICON.md](LEXICON.md)):
*the kernel* (the effect executor, the one piece of code allowed to touch the
world), *a snapshot* (a before-image: a copy taken before the op that will
change it), *the journal* (a write-ahead log: written before each op, so a
kill mid-burn still leaves a record), *newest first* (the order rollback
replays it), *reversible* (the kernel did it itself and has the snapshot to
prove it) and *irreversible* (something the kernel could not watch, and the
plan says so out loud).

## Effects

Every standard-library function declares one effect:

| effect | examples | needs a burn |
|---|---|---|
| pure | `len`, `json.parse`, `text.replace`, all methods | no |
| read | `fs.read_text`, `fs.glob`, `env.get`, `time.now_ms`, `hash.sha256_file` | no |
| write | `fs.write_text`, `fs.rm`, `fs.mv`, `json.save`, `csv.write` | yes |
| proc | `proc.run` | yes |
| env | `env.set`, `env.unset` | yes |

Reads are free because a dry run has to be able to look at the world to decide
what it would do. Writes, processes and environment changes are the world
changing, and they are only allowed inside a `burn { }` block.

The rule is enforced twice. `cig check` (which `cig run` performs first) walks
the script and refuses any effectful call that is syntactically outside a burn
at the top level, and warns about one inside a function body. At run time every
effectful call asks the kernel for permission, and the kernel refuses unless a
burn block is active on the call stack. A function called from inside a burn
may burn.

## Modes

| mode | effectful calls | run record |
|---|---|---|
| `cig run` | executed after being journaled | `~/.cigscript/runs/<id>/` |
| `cig run --dry-run` | simulated, collected into a plan printed at the end; reads see the pretend writes through the ghost filesystem | none |
| `cig check`, `cig eval`, `cig repl` | `check` never executes; `eval` and `repl` behave like `run` without a run directory | none |

Inside `burn unlit { }` every effectful call is simulated whatever the mode,
and the call is recorded as an *intent* rather than a plan entry. Intents are
printed after the run and saved to `intents.jsonl` in the run directory.

A simulated call returns a plausible value so the script can continue:
`fs.write_text` returns the byte count, `proc.run` returns
`{code: 0, out: "", err: "", simulated: true, ...}`.

**The ghost filesystem.** In a dry-run the pretend writes live in memory (an
overlay; a shadow filesystem), and every read consults it before the disk:
`fs.read_text`, `fs.read_lines`, `fs.exists`, `fs.is_file`, `fs.is_dir`,
`fs.size`, `fs.modified_ms`, `fs.list`, `fs.glob`, `json.load`, `csv.read`
and `hash.sha256_file`. A step that reads what an earlier step wrote works in
the dry-run exactly as it will for real; a simulated `fs.rm` or `fs.mv`
leaves a tombstone, so a later read of that path is `E520` ("removed earlier
in this dry-run by op 3 (delete notes.txt)") rather than a misleading
not-found, and a simulated `fs.cp`, `fs.mv` or `fs.rm` of a path that exists
nowhere fails in the plan the way it would fail for real. What the ghost
cannot see is what a hop would have produced: `proc.run` is simulated as an
empty success, so a step that reads a program's output file will not find it
in a dry-run. `burn unlit` never enters the ghost, in any mode: rehearsal
changes nothing, not even a pretend disk.

## The journal

Before an executed op touches the disk, the kernel writes a journal entry with
the state of every path the op will change:

| op | recorded before-state |
|---|---|
| write, append | the path: absent, a file (copied to a snapshot with its SHA-256), or a symlink (its target); if the path is a symlink, also the place the bytes land |
| delete, mkdir | the path: absent, a file, a directory (copied as a tree, links kept as links), or a symlink |
| copy | the destination, as for a write |
| move | the source as "moved to", and the destination |
| proc, env | nothing; these are marked irreversible |

A symlink is always recorded as a link, whatever it points at and whether or
not the target exists, and it is restored as a link. Writing through a link
changes the file it points at, so both the link and that file are recorded.

The journal is `journal.jsonl`, one entry per line. Snapshots live in
`snapshots/` next to it. A last line cut short by a crash mid-append does
not spoil the rest: `cig unburn` loads the entries before it, says the
journal was cut, and restores them. An op the operating system refused
before anything changed (a rename into its own subdirectory) is marked
undone with the same kind of marker, so rollback never "moves back" a file
that never left. A path that is not a file, a directory or a link (a named
pipe, a socket, a device) cannot be snapshotted and the op is refused
(`E702`) rather than hung on. If the kernel cannot journal an op (disk full,
permissions), the op is refused and nothing is changed.

**Durability.** The journal is write-ahead: the snapshot is copied and synced
to disk, the snapshot directory is synced, then the entry is appended and
synced, and only then does the effect happen. A process killed at any point,
or a machine that loses power, leaves a journal that `cig unburn` can replay.
The cost is measured, not guessed: 500 small `fs.write_text` burns in one run
on an ext4 NVMe laptop take about 0.48 s (roughly 1 ms per op), against
0.02 s in 1.0.0, which flushed but never synced. Reads, dry runs and pure
code pay nothing.

Directory deletes snapshot the whole tree, so deleting a large directory costs
a copy of it. Moves cost nothing: rollback moves the file back.

**When a run's record is durable.** Every real run writes its record
(`run.json`) and its line in the run index when it starts, so `cig runs`
lists it while it runs, and writes them again when it ends. The record is
flushed to the disk at the moment the run first has something to undo: its
first burn flushes the record and then the run's folder (the names of the
record, the journal and the snapshots in it), in that order, before it takes
the op's before-state, before the journal's first line and before the
effect. The journal's first line, which names its format, is flushed with
the entry behind it. A hop that says it only reads
(`proc.run(..., {reads: true})`) is not journaled before it runs (the pack
is watched around it, and what it changed there is journaled after), so it
makes the same flush before the watch begins and before the child starts,
with the run's `hops/` folder made first so the flush carries it. From then on the run is as
durable as every run used to be from its start, and its end flushes the
finished record as before. The run index is not flushed by a run: it is a
cache of the run folders, and a line that a power cut takes from its end is
found again (below, "A start reads none of the index"). So a run that burns
once waits for the disk six times, where it was eleven, and each burn more is
one more. A run that burns nothing (a dry run never had a
record) flushes nothing at all: no `fsync` from start to end. What a power
cut or an operating-system crash can do to such a run, and only to such a
run (a killed cig is not one: the kernel keeps what it was given):

- the run is missing from `cig runs` (its folder, or the record in it, never
  reached the disk), and an id the run handed out names nothing;
- `cig runs` lists it `interrupted` with no burns (the record written at its
  start is the one on the disk), and `cig doctor` has nothing to do for it;
- its `run.json` is there but does not parse (empty, cut short): `cig runs`
  lists it `interrupted`, "burned nothing", not `damaged`, because a run's
  first burn, and a `reads: true` hop, flush the record before the journal's
  first line and before the hop starts, so a record that is not whole beside
  a journal with no line and no `hops/` folder belongs to a run that changed
  nothing. Beside a journal with lines, or a `hops/` folder, it is still
  `damaged`, and so is a record that cannot be read for another reason
  (permissions);
- its record is there and its `journal.jsonl` and `hops/` are not: `cig
  unburn` says there is nothing to unburn;
- the run index ends mid-line: the next run cuts it back to its last whole
  line and reads the record of every run the index still calls running; a
  listing that finds it first rebuilds the index from the run folders and
  says so once. This one, and an index without its last lines, can also
  follow a run that burned: nothing of the run itself is lost with them.

A run that burned, or started a `reads: true` hop, is never in any of these
states: its record and its folder are durable before its first effect, with
the journal's first line (a burn) or the `hops/` folder (such a hop) in them.
A power cut during a `reads: true` hop leaves what it left before: the
record says `running`, `cig runs` lists it `interrupted`, and what the hop
changed before the watch could journal it is in no journal, as it never
was. `cig doctor <id>` then reports it with `E706`, not as a run that
stopped before it burned anything. What the trial reads to find
a script's last good version is the run records, so a run that burned nothing
and was lost to a power cut is not counted there either.

**Every one of these states is tried.** `scripts/power-cut.py` records what a
run asks of the disk, and has the power go after each of its calls, with any
part of what was not flushed on the disk or not. In each state it asks `cig
runs`, `cig runs --verify --deep`, `cig unburn` and the next `cig run` for
what is promised here. CI runs it over fixed scripts and over scripts by lot,
the undoing of each included.

### Durability, by platform

The journal is write-ahead: the snapshot and the entry are flushed before the
effect happens, so a crash between them leaves a record that `cig unburn`
can act on. What "flushed" means is the platform's:

- **Linux and the BSDs:** `fsync` on the snapshot, `fdatasync` on the
  appended entry, `fsync` on the directory that gained the file.
- **macOS:** `fsync` stops at the drive's cache; every flush here is
  `F_FULLFSYNC` (what the standard library's `sync_all` already is on Apple
  targets), which asks the drive to write it out, with `fsync` as the
  fallback on a filesystem that refuses it.
- **Windows:** `FlushFileBuffers` on the snapshot and the entry; the
  directory is flushed through a handle opened with backup semantics where
  NTFS allows it, and left to the filesystem's own journal where it does not.

### Where a before-state is kept, and when it is flushed

A native op's before-state (the file an overwrite, an append, a delete or a
copy is about to change) is kept in the tin, as a hop's is, named by the hash
of its own bytes, so the same bytes kept fifty times are stored once and a
one-byte change in a large file stores one new chunk:

- **under 16 KiB:** a record in a *pack*, one file holding many small
  before-states (see "Packs" under "The tin"), so a 300-byte snapshot does
  not take a 4 KiB block of its own;
- **16 KiB to 2 MiB:** one object;
- **2 MiB or more:** content-defined chunks under a recipe.

An object, a chunk or a pack's record is kept compressed (zstd, level 3)
where that saves at least a tenth, and as it is where it does not (noise,
media, archives). Its name is the hash of the bytes uncompressed, so dedup,
`cig tin verify`, `gc`, parcels and the vault agree on it whatever form it
is stored in. The journal entry names the tin object, recipe or pack, with the
file's mode and modification time beside it. Secrets stay sealed and
directories are still copied into the run's own `snapshots/` folder. A run
from cig 1.20 or earlier has its snapshots in `runs/<id>/snapshots/` and
unburns exactly as before, as does a run that names plain tin objects: the
restore reads every form.

A finished run's journal stays at `journal.jsonl`: the layout a tool that
reads a run's folder by name documents is unchanged. `CIG_JOURNAL_ZST=on`
compresses it to `journal.jsonl.zst` (zstd, level 3): the lines are not
rewritten, the chain is checked over the decompressed lines, so
`cig runs --verify` judges it as it judges a plain file and a line edited
inside the stream breaks the chain. `cig unburn` makes a compressed journal
plain again, appends its marks, and leaves it in the form the setting asks
for. A `.zst` journal written by an earlier cig is read without the
setting turned back on. A compressed journal is never decompressed past
one gibibyte: one that would come to more is refused (a run can arrive
from another machine in a parcel, and a few kilobytes of zstd can stand
for gigabytes), and a journal larger than that stays plain when its run
ends, so cig writes none it would not read back.

**The group sync, and the window it leaves.** The journal's write-ahead sync
is per line, as always: an op's line is durable before the op runs. What
changed is the flush of the before-state's own bytes. It is no longer one
`fsync` of the object and one of its folder per op: the flushes are collected
and done together, when 64 snapshots have been kept or 10 ms have passed since
the first unflushed one (checked at the next op), and always before a process
is run, before the run record is written, and when the journal closes. So after
a power loss or an operating-system crash (a killed cig is not one: the
kernel keeps what it was given), the last few ops, at most 64 and 10 ms of
them, can have a durable journal line whose snapshot did not reach the disk.
The unburn then refuses that op with `E703` (the snapshot is missing or does
not hash to its name) instead of restoring wrong bytes; nothing is written
over the file. `CIG_SNAPSHOT_SYNC=op` flushes every snapshot as it is kept,
as before, for a machine where that window is not acceptable.

## Rollback

**A rollback that is cut short** (a kill, Ctrl-C, a power cut) is gone on with
by the next `cig unburn` of the run, which says so. What was put back is
marked in the journal once the disk has it: `restored` marks, at the end of
the pass. An entry without its mark is put back again, which changes nothing
but for one kind: a move. The journal keeps no copy of what a run moves, so
the file itself has to come home, and what is newer than the move must not
be put back a second time over it. So a move back is written down twice:
before it is made, with everything newer marked, and after it, before
anything older is touched. `cig unburn` writes a first line too, `"rollback":
"begun"`, with the number each moved file has on its file system. `cig runs
--verify` names a run whose unburn was cut short. `cig unburn` still refuses
a path that is neither as the run left it nor as a rollback of it leaves it
(E704): that is somebody's work, or a state that the journal has no word of,
as where folders were moved into each other. `--force` finishes the unburn
there. It never begins it again.

**A move across disks** is a copy and a removal. The copy is made beside its
place, flushed, and put in the place in one step, and only then does the
original go. A copy that fails, as on a disk that fills up, leaves both
places as they were, and the journal says that the move never happened.

Rollback replays the journal newest entry first. For each recorded before-state:

- *absent* → the path is removed if it now exists;
- *file* → the snapshot is copied to a staging file beside the path and swapped
  in, so a failure half-way leaves what is there untouched;
- *directory* → the snapshot tree is staged beside the path and swapped in;
- *symlink* → a link to the recorded target is recreated;
- *moved to X* → X is renamed back to the original path.

Irreversible ops (processes, environment changes) are listed under "cannot
undo" so nothing is hidden. Rollback happens automatically when a `cig run`
fails with an uncaught error (disable with `--no-rollback`), and on demand with
`cig unburn <id>`, which works on a run that finished successfully too. The run
record's status becomes `rolled_back` or `unburned`.

`cig unburn` checks before it touches anything. Every snapshot the journal
needs must exist and match its recorded SHA-256, and every moved file must
still be where the run put it (or be put back by a later entry's own
rollback). If anything is missing, the whole rollback is refused with `E703`
and nothing is restored; `--dry-run` lists each problem, and `--force`
restores what can be restored and reports the rest.

`cig unburn` is idempotent: a run that was rolled back already is refused with
`E705`, because restoring the old snapshots a second time would overwrite
whatever happened since. `--force` overrides that too, deliberately. A
rollback that left some restores failed is the exception: a plain
`cig unburn <id>` retries those alone and leaves what was put back as it is,
and `cig unburn <id> --force` does the same with the changed-since checks
overridden. `--force` never redoes an entry an earlier pass already put back:
an older run unburned in between may have rewound those files, and putting this
run's before-images over its restores would make every run below it refuse with
`E704`.

**What a rollback displaces is kept.** A hop's write set was observed, not
performed, so the kernel cannot tell the hop's bytes from a save made while
the hop ran. For a hop entry, a file the rollback removes or rewrites is
moved into the tin first, the report line says `its bytes went to the tin`,
`cig runs <id>` lists them under `took`, and `cig unburn <id> --give-back`
puts them back, moving what is there now into the tin in turn, so the step
can be reversed again; `--give-back --dry-run` lists what it would put back
and what is there now, and a path changed since the rollback is refused
without `--force` (`E704`). A directory a hop made is removed only when it is
empty: what was put in it since stays, and so does it. A file the hop left
that changed again after the hop ended is left alone, listed with the
`--force` that restores over it. `cig unburn` holds the pack's lock while
it works, as a run does (`E759` for a run that is using it).

**A stretch of history (1.17.0).** `cig unburn --last N` puts back the
newest N runs that changed something, `--since 2h` every run started in the
last two hours (`90s`, `30m`, `3d`, `1w`), and `--to <id>` every run after
that one, which stays. `--pack DIR` keeps to the runs that worked in that
folder. A stretch takes each run's own work: a child goes back through its
parent, and a run that burned nothing, or is back already, is skipped. It
shows one plan first (the runs, the ops, the files, what is irreversible),
asks at a terminal (`-y` does not), and `--dry-run` stops at the plan.
Then each run is put back as `cig unburn <id>` would, with the same checks,
newest first. The first run refused stops the stretch: the runs after it stay
undone, it and the ones before it are untouched, and the message names it and
why. Once that is resolved, `cig unburn --continue` takes up the same stretch,
and a run back already is never undone twice. A stretch will not start under a
run that is still running.

**Interrupted runs.** A run whose process died mid-burn is left with the
status `running` and no totals. `cig runs` recognises it (the pid is gone,
the journal is intact), shows it as `interrupted` with its burn count taken
from the journal, and `cig doctor` reports it with `E706` and, under `--fix`,
offers `cig unburn <id>`. A run whose process stopped before its first burn
is `interrupted` with no burns: there is nothing to put back, `cig doctor`
does not report it, and `cig doctor <id>` says it stopped before it burned
anything.


**A file another program holds open (Windows).** A restore stages the
before-image beside the path and renames it into place, which Windows
refuses while another program holds the file without delete sharing (an
editor, an antivirus scanner, an indexer). The swap is retried for about a
second and a half, then the content is written back in place through a
handle the other program's sharing does allow, and the restore line says
`in place: another program held it open`. When even that is refused, the
run stays `rollback_incomplete` and the line says to close the program,
after which `cig unburn <run>` finishes the job.
## The pack, hops, and compensations

A **pack** (`pack { "./build" }`, `LANGUAGE.md`) is the declared scope: the
kernel refuses any native write outside its roots (`E751`; the checker
catches literal paths first, `E750`) and prints the pack in the plan header.
Paths are resolved before they are judged: a symlink inside the pack that
points outside is outside, and the refusal says where the write would land.
The same holds for a hop: a link inside the pack that leads outside it is a
door, not a part of the pack, so nothing behind it is walked or journaled,
a write through it is reported as outside the pack (`E752`), and a rollback
never removes a path whose real place is outside the pack. Where a door
leads is watched shallowly (three levels, five thousand entries); a door
to the pack's own ancestors (a Wine prefix's `z:` leads to `/`) or into
`/proc`, `/sys`, `/dev` or `/run` is not watched, since the machine changes
there by itself, and past the cap only what both walks saw is compared. An empty root
is refused (`E755`): it would have meant the whole working directory.
A **hop** inside a pack is *observed*: the pack's files (mtime, size,
mode), directories (mode) and links (target, and what the link leads to)
are listed before the child runs and again after, and the difference is
journaled as the hop's write set: files the child created are reversible
(`hop created`, rollback removes them), files it modified or deleted are
irreversible with the detail (`hop modified`, `hop deleted`) unless the tin
kept them, a directory it deleted or replaced with a file is made again on
rollback (`(directory)`), and changes in the child's working directory
outside the pack are reported as `E752`. The scan skips `.git`,
`node_modules`, `target` and `.cigscript`, never hashes content, reads the
tree on every core into a compact sorted list (about 60 bytes an entry, so a
million entries is a laptop's business), reuses the scan before the hop for
every directory whose modification time has not moved, and stops only at
`watch_cap` entries (five million, a memory guard): past the cap it warns up
front, journals nothing as created and asks the disk before calling a file
deleted, so a rollback never removes a file that existed before the run. One run at a
time holds a pack: a second run on the same or an overlapping pack is
refused with `E759` while the first runs, because hop watching would read
its writes as the hop's.

A **compensation** is the other half. `burn (s) { ... } unburn { ... }`
journals the `unburn` block's source and the state map `s` when the block
completes (`Op::Compensate`, reversible: it *is* the reversal). A state may
nest as deep as it likes: one of more than 100 levels, or one that holds the
same large parts many times, is kept as flat rows (`state_rows`), each list and
each map after those it holds, where `[n]` stands for row `n`. The block's
source is called `source_with_rows` there, and the journal says
`{"format": 4}` before the first of those. Only then are the block's
irreversible ops stamped `compensated`, in the journal as on disk. Rollback,
here or in `cig unburn` later, runs each compensation at its place in the
newest-first order, in a fresh interpreter with effects allowed and nothing
journaled. Hops inside such a block are labelled `compensated` in the plan,
the journal and the rollback report, never `irreversible`; a block that
fails half-way records no compensation, so its hops stay honestly
irreversible. No pack reverses `git push`; that is what the compensation is
for, and the pack and the compensation are two halves of one feature. A
hop can supply the compensation itself through the burn protocol
([PROTOCOL.md](PROTOCOL.md)): a `compensate` line in `CIG_JOURNAL` is
journaled like a block's `unburn` and runs the same way, as a command.

## Chains

A chain (`docs/CHAINS.md`) adds nothing to this model and needs nothing from
it: its steps burn like any code, so `cig light --dry-run` plans every step,
a failed chain rolls back everything its earlier steps burned, and
`cig unburn` reverses a chain that finished. The chain report records timing
per step; the journal records the effects.

## Run records

```
~/.cigscript/runs/20260926T021500-3fa9c1/
  run.json        script, its SHA-256, args, cwd, pid, timings, status, burn counts, the failing diagnostic
  journal.jsonl   executed ops with before-states; compensations; `undone` markers left by a retry
  snapshots/      copies of trees (and, from cig 1.20 or earlier, files) as they were before each op
  tin.packs       the packs of small before-states the run wrote to, one id a line
  after.json      what the run left behind, for the changed-since check on unburn
  intents.jsonl   unlit burns (only when there were any)
```

Beside `runs/`, the state directory holds `ashtray/` (every report cig made
about its own bugs, yours until you send them; `crashes/` from before 1.7.0
is read too), `reports/` (bundles written by `cig report-bundle <run> --out`), `humidor/`
(every other version of cig kept for pinned scripts and old journals, one
directory per version with `index.json` beside them; see `cig versions`),
`tin/` (below), `runs-index.jsonl` with `runs-good/` (the run index and
each script's last good run, both caches of the run folders; see "Quick at
ten thousand runs" below) and `update-check.json`.

## The tin

`~/.cigscript/tin/objects/<sha256>` holds the before-bytes of files a hop
may change, outside the project where `git clean` or a task gone wrong
cannot reach them. A hop with `touches` has every existing file under its
globs stashed there before it runs, one object per distinct content, so a
formatter that changes three lines of a file stores that file about once
and fifty runs of the same chain store it once. On rollback a modified or
deleted file comes back from its object, which is re-hashed against its
name first: a corrupt object is refused, never written.

**Chunks and recipes.** A file of 2 MiB or more is not one object but a
*recipe* (`tin/recipes/<sha256 of the file>`): the ordered list of its
chunks, each an object named by its own hash, with the hash and size of
the whole. The chunks are content-defined (FastCDC, 16 KiB at least, 64 KiB
on average, 256 KiB at most), so their boundaries depend on the bytes and
not on offsets: a one-byte change in a 200 MB lockfile stores the chunk it
landed in, an insert at the start moves one boundary, and fifty runs that
each change the file a little cost a tin a small multiple of what changed.
A restore streams the chunks into a staging file beside the destination,
checking each against its name and the whole against the hash the journal
recorded, and a missing or corrupt chunk refuses the restore before
anything at the path is touched. `cig tin` reports the bytes stored next to
the bytes the kept files would take written out, so the saving is visible;
`cig tin verify` checks every recipe names chunks the tin holds; `gc` keeps
every chunk a live recipe names. Smaller files cost exactly what they did
before, and a large file a 1.4 cig kept whole restores as it always did.
Measured in [FINDINGS.md](FINDINGS.md): twenty one-byte edits of a 200 MB
file cost the tin 202 MB, where 1.4 stored 200 MB a run.

**Packs.** A native op's before-state under 16 KiB is a record in a pack,
`tin/packs/<id[..2]>/<id>` (`id`: 32 random hex digits). One cig process
writes one pack at a time, front to back, and never appends to a pack
another process wrote; a pack over 32 MiB is finished and the next record
starts a new one. The file is `CIGPACK1` followed by records:

```
sha256 (32) | form (1: 0 as is, 1 zstd) | raw length (u32 LE) | stored length (u32 LE) | check (4) | bytes
```

`sha256` names the object's own bytes, uncompressed; `check` is the first
four bytes of the SHA-256 of the 41 header bytes before it. The headers are
the pack's index: an unburn reads a pack once, walks its headers, and
restores every object it needs from it from memory, each decompressed and
hashed against its name before it is written. The journal line naming a
record is written only after the record's write returned, so a killed cig
leaves at most one record cut short at the end of its pack, which no line
names: the walk stops at a header or payload that is short, and a whole
header that does not check is reported by `cig tin verify` as damage. A run
lists its pack ids in `runs/<id>/tin.packs` before the pack's first record,
so `cig tin gc` keeps a pack while any run lists or names it and removes it
whole once none does. The same bytes kept twice by one process are one
record; a small before-state the tin already holds as an object is not
packed again.

**Compressed objects.** An object or chunk that zstd shrinks by at least a
tenth is `tin/objects/<ab>/<sha256>.zst`, one zstd frame whose bytes hash to
`<sha256>`; the rest are kept as they are, under the bare name. Either form
restores, verifies and goes to the vault (which keeps every object
uncompressed under its name, packed or not) the same way.

**Sealed.** A tin that is on for a whole project would keep every old
`.env`, private key and kubeconfig it ever saw in the clear, for as long as
a run refers to it. So a secret is sealed: encrypted with
XChaCha20-Poly1305 in the STREAM construction (the `chacha20poly1305`
crate; nothing home-made), a megabyte a segment, every segment
authenticated and the last one marked, so a byte flipped, a tail cut off or
a different key is refused on read and nothing is written. A sealed object
(`tin/sealed/<random id>`) is named by a random id, bound to that name, and
never shared between files, so two equal secrets do not reveal that they
are equal; the journal keeps the plaintext's hash and size, so the bytes
are checked on the way back whatever the ciphertext says. What is a secret:
a built-in list of names (`.env` and `.env.*`, `*.pem`, `*.key`, `id_rsa*`,
`id_ed25519*`, `id_ecdsa*`, `id_dsa*`, `*.p12`, `*.pfx`, `credentials*`,
`*secret*`, `.npmrc`, `.pypirc`, `kubeconfig`, `*.kdbx`, `.netrc`,
`.git-credentials`, `*.ppk`, `*.jks`, `*.keystore`), whatever a pack root's
`.cigseal` lists (one glob per line, like `.cigignore`, applying to the tree
below it), a hop's `touches_sealed: ["data/*.db"]` (its files are kept, and
kept sealed), and a native write that says so,
`fs.write_text(p, t, {sensitive: true})`. The `seal` setting is `secrets`
by default, `all` seals everything the tin keeps, `never` turns it off. The
run directory's own snapshots of secrets are sealed the same way
(`<name>.cig-sealed`, the mode in the journal), a secret inside a tree
snapshot too, and what a rollback displaces from a sealed path stays
sealed. The key is 32 random bytes made on first use and kept in the OS
keyring (Secret Service on Linux and the BSDs, Keychain on macOS, Credential
Manager on Windows) under `cigscript` / `tin-seal`; where no keyring
answers within five seconds, in `~/.cigscript/tin/seal.key`, readable by
its owner alone, and a note says so once (`seal_key = file` makes the file
the rule, and tests use it). The plan says `(sealed)` and counts sealed
files in a hop's `touches` line; `cig runs <id>` labels the entry
`(sealed)`; `cig tin` counts sealed objects apart; `cig tin verify` opens
every one with the key (`--quick` checks the shape alone). When the key is
gone while sealed objects or snapshots depend on it, no new key is made
behind your back: a restore refuses naming the key and where it was
(`E703`), a run that would seal says so and keeps the change irreversible
(`E757`), and the message says what to do, put the key back or move the
sealed objects away to start over; on a machine with nothing sealed (a new
one) the first use makes the key. A key file found when the setting asks
for the keyring is used, never shadowed by a fresh keyring key. `cig tin gc
--sealed-orphans` clears the sealed objects the key does not open (a parcel
imported with `--allow-sealed-missing` leaves such), and refuses to guess
while the key itself is missing. In memory the key lives in a type that
is not `Copy` and whose `Drop` writes zeros over the bytes through a
volatile store, so a move leaves no stack copy behind and the allocator
cannot hand the bytes out again (a compile-time assertion refuses a `Copy`
impl on it).

**Rekeying.** `cig tin rekey` makes a fresh master key and walks every
sealed object the tin holds and every sealed snapshot a run keeps,
re-sealing each under the new key; afterwards the keeper (the keyring or
the key file, whichever `seal_key` says) carries the new key. A rekey
waits for no one and refuses while a run is in progress: every cig
process that will seal or sign takes the `rekey.lock` file's shared
lock at its first key read and keeps it for the lifetime of the
process; `cig tin rekey` then tries that lock in exclusive
non-blocking mode and refuses with `E720` as soon as any live run
holds it, saying so. A run started while a rekey holds the exclusive
lock blocks on the same key read (with one note on stderr) until the
rekey finishes, and then uses the new key: nothing is ever signed or
sealed under a key the rekey is about to retire. A second
`cig tin rekey` while one is held is refused with the same code,
saying "another rekey". Each object is re-sealed with the plaintext
kept in memory, never beside the file; the result is written to a
`.rekey` temp beside the original, decrypted with the new key to
verify, then renamed onto it. The walk is crash-safe: while it runs,
the old key sits at `seal.key.old` and the new one at `seal.key.new`
beside the keeper's primary file, with a `rekey.in-progress` marker
next to them; so any sealed object is readable under one of the
stashes no matter when a crash lands, and `cig tin verify` is quiet.
A command that needs the key while a rekey runs waits for it, at most
`rekey_wait` seconds (30 unless set; 0 does not wait), and then stops with
`E720` saying a rekey is running. A second `cig tin rekey` after a crash picks up where the walk left
off and finishes without starting over. On resume, the keeper's
current key must equal one of the stash keys (a constant-time
compare): legitimate mid-rekey state always satisfies it; a planted
`seal.key.old`/`seal.key.new` pair from someone who does not know the
primary key cannot, so a planted pair never makes the rekey adopt an
attacker's key. The stashes are honoured as fallback keys only under
the same constant-time match (and only while the marker is on disk
and each stash is a private 0600 regular file), so a planted marker +
stash cannot make a journal, ledger line or sealed object signed under
an attacker's key verify or open either. Before anything is re-signed,
every format-3 journal and the ledger are verified under the current
key: a chain that does not fit, a journal signed by another key or one
that cannot be verified under any key this tin has refuses the rekey
with `E720` naming the run, and nothing on disk is changed (so
`cig tin verify` after keeps reporting the same break — nothing is
laundered). Unsigned (format-2) journals are left as they are, never
quietly upgraded to signed. The signed journals and the ledger are
re-signed under the new master's subkeys in the same pass; the ledger
rewrites `head` only on the last record for each run, not every line
(an older line keeps its historical head). Note: a ledger `head` kept
somewhere else stops matching after a rekey, since the subkey
changed, and `cig tin verify --head` needs the value from
`cig tin head` taken after the rekey. The keeper swap goes last and
is read back to prove it carries the new key: when it does not, both
stashes stay on disk, every sealed object is still readable, and a
later `cig tin rekey` finishes the job. The stashes are wiped and
unlinked on a clean finish, the fsyncs along the way are checked
(nothing is swallowed), and a leftover is reported, never ignored.
Refuses when the current key is not available (`E720`) or when the
key was handed over on a descriptor for the run only (same code:
there is no keeper to swap). Carrying the key to another machine by
hand: `cig tin key export` and `cig tin key import`, or `cig parcel
--with-key` below.

**Carrying a sealed run.** A parcel copies the sealed objects a run's
journal refers to as-is: they open on the other machine only when it has
the sealing machine's key. `cig parcel --with-key` is the shortcut: the
parcel's manifest also carries the 32-byte master key in hex. The parcel
file lands at mode 0600 — it is a secret, and the on-disk permissions
say so. `cig unparcel` reads the carried key, validates every sealed
object in the archive against it (not just a sample: one sealed object
not under the carried key refuses the whole parcel), re-seals every
sealed object and snapshot under the local machine's key in the staged
directory before placing the run, so either the whole import lands or
nothing does. The trade is that the parcel is a secret and the key
rides inside it: accepting one takes an explicit opt-in. `cig unparcel`
refuses a `--with-key` parcel unless `--accept-key` is passed, naming
the fingerprint computed from the carried key bytes (not the
manifest's own claim), so a malicious parcel cannot slip its own key
onto the machine silently and the operator sees what they are
accepting; the same fingerprint is printed when the key is accepted,
so a sender's expected fingerprint can be checked against it. The
raw key never leaves this process: `--json` output of both
`cig parcel` and `cig unparcel --show` strips the `sealing_key` field
from the manifest and carries `sealing_key_fingerprint` in its place.
`cig parcel` prints a warning when it writes a `--with-key` parcel;
`cig unparcel --show` says `key inside the parcel` when one is there.
A parcel without the key, on a machine with no matching key, is
refused as before unless `--allow-sealed-missing` is passed. `cig
parcel --with-key` with no readable key refuses outright and writes
nothing — rather than quietly write a parcel that nobody could have
opened.

**Git blob reuse.** Most files a hop touches in a git project are tracked
and unchanged since the last commit, and git already holds their bytes in
`.git/objects`. Such a file (tracked, and clean against the index: the
bytes on disk hash to the blob the index names, by git's own blob hash) is
not copied into the tin: the journal records the repository, the blob and
our SHA-256 (`(git)` in the record), and a restore reads the blob back
through `git cat-file`, checks it against that hash, and refuses other
bytes the way a corrupt tin object is refused. A blob reachable only from a
commit that is later rebased away could be collected by `git gc`, so the
run pins every blob it refers to under `refs/cig/runs/<run id>`, one tree
naming them all, until `cig runs --prune` drops the record and the pin with
it (`git-pins.txt` in the run directory names the repositories). That is
the choice over falling back to a copy when the blob is unreachable from
`HEAD`: reachability changes after the fact, a pin does not. A dirty or
untracked file goes to the tin as before, so does every file in a
repository the run cannot pin in, and git is only ever read, the pin
aside: nothing writes to the index or the working tree. `cig runs <id>
--verify` asks git for each blob's presence and size; a blob git has lost
is refused with the reason, naming the repository and the pin. The file's own mode
and modification time travel in the journal and are put back with the
bytes, so a `chmod` by the hop is undone and `make` sees the time it saw
before. A symbolic link is kept as a link: its target is all there is, the
journal holds it itself (`(link kept)` in the record), and a link the hop
retargeted, replaced or deleted comes back as the link it was, whether or
not `touches` named it. The tin also holds what a rollback displaced (the
hop's own output, or a save made while it ran) until `--give-back` or `gc`.
`cig tin` says what the tin holds, `cig tin verify` re-hashes every object,
and `cig tin gc` removes the objects no run in the history refers to
(`cig runs --prune N` frees more). An object is named by the hash of the
copy as it was written, so a file changing while it was stashed cannot
leave an object that lies about its name, and one already there is reused
only when it still hashes to its name. A hop lists the objects it stashed
in its run directory (`tin.pending`) before any exists under its name, so
a `gc` during the hop keeps them.

`cig tin` and `cig tin gc` also count what cig keeps beside the objects so
that a script starts faster. A script's lowered module is under
`tin/modules/`: `gc` removes the ones another build of cig made and the
ones no run has loaded for about 30 days. The native code `cig cherry warm`
made for a module is under `tin/native/`, one entry a module. `cig tin`
counts the entries and their bytes (`native` and `native_bytes` with
`--json`). `gc`, once it has swept the modules, removes an entry whose
module is no longer kept, one made for another version of cig, one made by
another compiler than the one `cig cherry warm` last ran, one no run has
loaded for about 30 days, and a file there that is no entry
(`native_removed` and `native_bytes` with `--json`). Beside the entries
`tin/native/` holds two files of the process a run starts to warm a
script whose profile has settled (`cig cherry __warm`, see the README's
cig-cherry section): `warming.lock`, which that process holds locked
while it works, so that one works at a time, and which holds nothing;
and `last-failure`, what the last such process failed on, or that it was
stopped three times before it was done (when, on which script, with
which compiler, and what), which `cig doctor` says in one line, the next
failure replaces and a success with the same compiler removes, the
process's or a `cig cherry warm` you type. `gc` leaves both, and nothing
counts them. The compiler this machine trusts is named in the native
key's own file in the keys directory, after the key: its maker, where it
lies, the last four marks (length and times) its file was seen with, so
that a home two machines share and a backup that links the file do not
make it a stranger, and the hash of its file with its answer to
`--versions`, so that a process nobody waits for neither hashes it nor
asks it again. `cig cherry why script.cig` reads all of this and writes
none of it: it lowers the script in memory, reads the kept profile
without moving its time, and starts the compiler with the question a
run's own process would put; no module, entry, trust, judging or
`last-failure` is written, so the tin is byte for byte and time for time
what it was. What ordinary runs
found of a module, which `cig cherry warm` compiles from, is under
`tin/profiles/`, one profile a module, at most 32,768 bytes each. `cig tin`
counts them (`profiles` and `profiles_bytes` with `--json`). `gc`, after
the modules, removes a profile whose module is no longer kept once no
run has read or written it for about 30 days, and a file there that is no
profile this cig reads (`profiles_removed` and `profiles_bytes` with
`--json`). So the profiles of a cig that was built or installed again,
whose modules `gc` removes at once, are there for each script's next run;
a profile whose module is kept is not aged. What a script's runs were
timed at with and without its native code, which decides whether it uses
that code, is under `tin/paces/`, one file a script of at most 1,632
bytes. `cig tin` counts them (`timings` and `timings_bytes` with
`--json`, `timings_open` for the scripts whose runs have not decided, and
`timings_slower` for those that were slower with their native code), `gc` removes one no run has read for about 30 days
(`timings_removed` and `timings_bytes` with `--json`), and `cig cherry
reset` removes a script's, or every one. Each is safe to
remove: a module is lowered again on its script's next run, a script
with no native entry runs on the bytecode until it is warmed again, a
profile is found again by the runs of its script, and a script is timed
again by them.

A `.cigignore` at a pack root (one glob per line, `#` comments) lists what
hop watching and the tin never look into; `.git`, `node_modules`, `target`,
`.venv`, `venv`, `__pycache__`, `.gradle`, `.terraform` and `.cigscript` are
skipped everywhere. Those trees are rebuilt, not restored. A hop's own
`skip` globs, and the `hop_skip` setting for every hop, leave more out the
same way (`HOPS.md`): what the hop changes there cannot be undone, and
`cig check` says so (`E310`).

**The stat cache** (`hop_statcache`, off by default; `HOPS.md`). The tin
can optionally keep an index of each touched file's
`(dev, inode, size, mtime_ns, ctime_ns, mode)` under
`tin/statcache/<pack hash>`, so a later hop whose files all match the index
reads none of them: their tin objects are known by hash. A restore never
trusts the index (`E704`'s before and after hashes still run), and
`cig tin verify --statcache` re-hashes everything the index remembers and
drops a lying entry as a tripwire report. A hop whose every file was a
cache hit leaves the index as it is (no rewrite, no `fsync`).

**Change notifications** (`hop_watch`, off by default; `HOPS.md`). A process
that runs several hops over one pack keeps a change watch on it, and a hop
over a tree nobody touched uses the scan the last hop ended with instead of
walking again. Any overflow or doubt falls back to the walk; a write through
a writable `mmap` or a hard link kept outside the pack raises no
notification, which is why it is off by default.

**Big files** are cut into chunks and restored on every core, byte for byte
as the serial path does it (`HOPS.md`).

Every record says what shape it is in: `run.json` carries `"format": 1`,
`after.json` `"format": 2`, and the first line of `journal.jsonl` is
`{"format":2,"prev":"…"}` (a marker, so a cig from before formats reads
past it). A newer cig reads every older format and never rewrites an old
record in place; a format it does not know is refused by its number with
the version that wrote it (`E808`), and `cig unburn` hands the run to that
version from the humidor instead of guessing.

**The hash chain.** From format 2 (1.5.0) every line of the journal carries
`prev`: the SHA-256 of the line before it exactly as written, and the first
line that of the run's id. When the record is saved, `run.json` keeps the
hash of the last line (`journal_head`). `cig runs <id> --verify` runs every
check `cig unburn` runs before it touches anything, in the same order, and
fails exactly when unburn would refuse, naming the same code: it walks the
chain and reports the first line that does not fit (edited, removed or
reordered; in a signed journal, a line whose signature is not your key's),
compares the head with the record (lines added or removed since), asks the
ledger where the journal ended (`E709`: cut short, or an older copy swapped
in, though the record was made to agree), and checks every snapshot and tin
object a rollback would need against its recorded hash (`E703`). `cig unburn` walks the chain before it changes
anything and refuses a broken one with `E760`, and a head that does not
match the record the same way (the last line has nothing after it to carry
its hash; the record carries it, and an unburn or a give-back saves the head
again after the markers it appends); `--force` restores from the journal as
it is, knowingly. A format 1 journal has no chain, is read as it
always was, and the markers an unburn appends to it carry no `prev`. This
is tamper evidence, not secrecy: anyone who can write the journal can
recompute the chain, unless the head is kept somewhere they cannot write
(a note of `journal_head` elsewhere makes the record checkable against it).

A run's status is one of `running`, `ok`, `failed`, `rolled_back`,
`unburned`, `unburn_failed`, or `interrupted` (derived when a `running`
record's process no longer exists). Burn counts shown by `cig runs` come from
the journal, which is authoritative even when the run never wrote its totals.

Run ids sort chronologically (UTC). `cig runs` lists them, `cig runs <id>`
shows one with its journal, `cig runs --prune N` keeps the newest N, and
`CIGSCRIPT_HOME` relocates the whole state directory (tests use this to stay
isolated).

Two settings prune after every run, as `cig runs --prune` does, each pruned
record a ledger line: `keep_runs N` keeps the newest N, and `keep_days N`
drops records started more than N days ago. Both are 0 by default, which
keeps every run. Neither drops a run with work left: one still running, one
interrupted, or one whose unburn failed. Neither they nor `cig runs --prune`
drop a pinned run: `cig runs --pin <id>` keeps the run before a migration or
a release whatever they say (`cig runs` marks it `(pinned)`), and
`cig runs --unpin <id>` lets it go. `cig runs --pruned` lists the runs that
went on purpose, from the ledger, newest first: when, how (`pruned`, or
`forgotten` by `--forget`, or `budget` when `history_budget` made the
choice) and the status each last had, so a missing run is explained.

**Quick at ten thousand runs (1.19.0).** `cig runs` reads a compact
**run index** (one JSONL file beside the home's run folders), kept in
step as runs start, finish, are pruned, forgotten or unburned, instead
of opening every run folder. Writers serialise on `runs-index.lock`, so
two concurrent runs never interleave; a run's lines are flushed with its
record (at its first burn and at its end), and a run that burns nothing
leaves its lines to the system to write back, so another run's flush can
carry such a line to the disk without its record: the default table
`stat`s each `run.json` it shows (one call a row) and reads the folders
instead when one no longer matches its line; a hand-edited or hand-deleted
`run.json` is caught on a cheap stat; and a torn tail from a crashed
append is a cache miss, so the next listing rebuilds the view from the
folders and says so once. **No run rewrites the index (1.27.0).** An
append costs the same whatever the index holds, and the appending run
never compacts it. The rewrite that drops superseded lines (a run's start
line once its end line is there, a pruned run's lines) happens where
nobody waits for a script: at the end of every batch of removals, in
`cig tin gc`, and in a full `cig runs` listing and the lowering's child
when the file is past twice its size at the last rewrite (kept in
`runs-index.fresh`) plus 64 KiB. With none of them the index holds two
lines a run kept, and nothing reads it whole at a start. **A start reads
none of the index (1.27.0):** the two things a start asks of it (which
runs may still hold a boxed hop's layers, at every start, and a script's
last good run, at `cig run`) are answered from `runs-good/` beside it.
`runs-good/<first two characters>/<script sha256>` is one small file a
script, naming its newest run that went through: the look is one file
found by the script's hash, the same at one script and at ten thousand,
and that run's own `run.json` is then read to confirm it.
`runs-good/mark` says how much of the index those files account for
(its length, its last 64 bytes, which file it is and when it was
written), the runs folder's stamp, and the flagged runs; every append
moves it, and a start holds it against one `stat` of the index and one
of the runs folder. What the mark does not cover is brought level by
whoever reads or appends next, under the index lock:

- lines past the mark (an older cig's, which knows nothing of
  `runs-good`) are folded in, at the cost of those lines;
- an index an older cig rewrote, or a mark that does not pass its
  checksum, has the files made again from the index's text;
- a runs folder that is not as the index's last line left it (a run by
  cig 1.19 or older, a folder removed by hand) has its names listed once:
  only the folders the index does not name are opened, a run whose folder
  is gone gets its `rm` line, and no script's file is read for it;
- an index that is missing, or holds a line that is none of its own, is
  written again from the run folders, as it always was.

A copy of the home (`cp -r`, a restore) is known by its runs folder being
another folder: the mark is then held to what a copy keeps (the index's
length and bytes, the count of run folders) and not to inodes and times,
so the first start in a copied home is an ordinary one. A run's folder is
made, and a pruned run's folder removed, under the index lock with the
line that says so, so a start beside either waits for the line and has
nothing to bring level.

Both kinds of file are written in place, in one write, and are never
flushed, and neither are the index's own lines. **After a power cut** the
system may have kept the mark and lost a script's file written just before
it; the file then names the run before, and nothing in it says so. Or it
has lost the index's last lines. So a mark is believed in full only in the
boot it was written in (Linux, macOS and Windows each say when that was). A
mark whose file is older than this boot does not cover the index's last
64 KiB: the first start after a boot reads those lines for its script, and
the first run writes what they say into the files and the mark anew. A run
that those lines call running is over, since no run outlives a boot: its
record is read, and where that says how the run ended, the index gets the
line it lost. A run the index does not name at all is found by its folder,
as above. **What is left:** a script's last good run can still read as the
one before it after a power cut (the trial then compares with an older
version than it should, until the script next goes through or `cig runs`
lists the runs) where more than 64 KiB of index, about 58 runs, was appended
in the seconds the system held the files back, and where the clock was set
ahead of the true time by more than the machine was off. On a system that
cig knows no boot time of, a run that burned flushes its index line.

**A `runs-good` that cannot be written** (a file or a folder in it is
another user's, as after one run with `sudo`, or is no plain file) is
moved aside whole as `runs-good.aside` and made again from the index,
once. Where a folder set aside earlier is still there, or the new one
cannot be made, an empty `runs-good.refused` is left beside the index:
from then on a start reads the run index's text for its script's last
good run and tries no repair. `cig doctor` has a line for either state,
with what to remove; `cig runs --reindex` tries again. A disk with no
room is neither: the files stay as far as the mark says and the next
run tries again.

`runs-good` is a cache of the index, as the index is of the run folders.
Removing it is safe when the whole folder goes (it is made again from the
index at the next start); removing one file or one folder inside it is
not, because a script with no file reads as a script that never went
through. A file there is opened as a plain file and as nothing else: a
link is refused and a pipe is not waited on. A script whose file names a
run that is gone (its folder removed by hand) has the index read for its
next good run at each start until a compaction sets the file right: a
start writes no script file. A ledger append reads only the
ledger's last two lines (the head and the subkey it chains on); the
whole chain is verified where a verdict is read. `cig runs --prune`, `keep_runs`,
`keep_days` and `history_budget` end with one compaction instead of N
`rm` lines, and the compaction gives a script whose newest good run went
its next one; `keep_runs` reads the live count from the index first and
skips the folder scan when it is already under the limit, so every
`cig run` no longer pays a listing cost (#178). `cig runs --reindex`
rebuilds the index by hand from the run folders, for an index torn
past rebuild or oversized after a long time off; `cig doctor` reports
one more than 4× its live size.

`cig runs --verify` with no id reads each journal's **last line** on
the fast path and compares its computed chain head with both the
record's saved head and the ledger's head for that run, so a journal
cut short, an older journal swapped back in or a stale cached record
is caught without opening every journal (#177). A missing or empty
ledger, with sealed runs on disk, is a problem (not a silent `ok`): the
fast path falls back to a deep walk so the chains are still checked,
and the exit is non-zero. So is a ledger that cannot be read, said with
its cause (#215): a key file that is there and is not a key (empty, the
wrong length, a character that is not a hex digit) is `E765`, naming
the file and what is wrong with it, never what it holds; a key file
that is gone is said to be gone, and verifying makes no new key in its
place; a well-formed key that is not the one the history was signed
under is the ledger's broken chain (`E764`). `cig runs <id> --verify`
does not pass a journal whose chain it could not check for want of the
key, and the whole-history walk counts such journals and says so once.
`--deep` walks each
journal's full chain as `cig runs <id> --verify` does, slower but
opt-in. E704 attribution keeps the one-pass-per-path, first-twenty-
named behaviour (#128).

`history_budget` caps the history as it grows, the run records and the
tin. It is off by default so nothing is pruned on upgrade; `cig doctor`
shows the history's size and suggests a value (about 5% of the free space,
from 1 GB to 20 GB), and you pick your own. Set to a size (a number of
bytes, or `500MB`, `2GB`, base 1024), it is checked after each run and on
`cig runs --prune`: the oldest runs go until the history fits, then the tin
is collected. A tin object counts as freed only when the last run that
refers to it goes, so no more is pruned than must be. Never pruned: a
pinned run, a run with work left (running, interrupted, an unburn that
failed), a run holding a box layer that waits for approval, a run younger
than `history_keep` (30 days by default; `90s`, `30m`, `2h`, `3d`, `1w`, or
`off`), and the newest run. The budget can be exceeded for those, and `cig
doctor` says so. Each prune is a ledger line with `status = budget`, so
`cig runs --pruned` says `how = budget` for it.

## Keeping the tin private

The tin is your undo, so cig keeps it to you and keeps the key that seals it
out of reach of what cig runs.

- **Owner-only.** The state directory is created `0700`, its files `0600` and
  its objects `0400`, set explicitly. An older directory readable by other
  users is tightened to owner-only. One that other users can *write*, or
  that another user owns, means your undo is not safe there: on a terminal cig
  refuses (`E707`) and names the fix (`chmod 700 ~/.cigscript`); unattended it
  warns once and carries on, so CI and containers are never broken by a
  surprise refusal. `cig config tin_perms` is `strict` (the default), `warn`
  or `off`.
- **The key lives apart from what it opens.** The fallback key file is kept in
  the OS config directory, not in the tin, so a copy of the tin does not carry
  the key. The stored secret is a master key; each use derives its own subkey
  with HKDF-SHA256 under a label, so the seal key, and later the journal and
  ledger MAC keys, are never the same key. `cig tin key export` wraps the key
  with a passphrase to carry to another machine, and `cig tin key import` puts
  it back. `cig doctor` reminds you once to back it up when sealed objects
  exist and it was never exported.
- **The keys folder is private, and checked.** The folder beside the state
  root (`~/.cigscript-keys`) is made `0700` from the start (not a
  `mkdir` followed by a `chmod`), so there is no window where it exists
  with wider permissions, and a folder that appeared while it was being
  made is checked like one that was there before. On every run cig
  verifies, OpenSSH-style, that the folder is owned by you and not
  writable by others, and that `ledger.jsonl` and `rekey.lock` are owned
  by you and are regular files (not symlinks). The seal key is checked
  where it is read, on the file actually opened (no link followed): yours,
  with one name, closed to others. A `seal.key` others could read is
  refused: chmod it 600, and if anyone else could have read it, `cig tin
  rekey` for a key nobody has seen (never move it aside: a new key opens
  nothing the old one sealed). The
  ledger and the lock hold no secret, and the folder keeps others out, so
  one of yours that is more open than 0600 is made 0600 and used. Where
  any of the rest is not so, cig refuses with `E721` and names the path,
  the owner and the mode. With `CIGSCRIPT_HOME` under a
  shared parent (such as `/tmp`, `/var/tmp` or `/dev/shm`), the folder
  is placed under a per-user name (`.cigscript-keys-<uid>`) rather than
  the shared `.cigscript-keys`, so two users under the same parent
  never share one folder (#176). `CIG_KEYS_DIR` and `CIG_SEAL_KEY_FILE`
  point somewhere else but do not weaken the checks. `cig doctor`
  prints the folder's owner and mode and names the problem, without
  creating the folder.
- **The tin guarded.** From 1.10.0 a boxed hop on Linux sees the state
  directory read-only and the key folder empty: in the user and mount
  namespaces the box is made in, the state root is bound over itself and
  remounted read-only after the hop's own layers and the inbox were bound
  writable underneath, and an empty tmpfs goes over the key folder. A hop
  that overwrites or deletes a tin object or a journal gets `EROFS`; one
  that looks for the key finds nothing.
  From 1.19.0 the guard also hides `tin/` and `runs/` from a boxed hop
  **entirely**, not just makes them read-only: an empty tmpfs goes over
  each, and the one file under them that the hop legitimately writes to
  (its burn-protocol journal, the file `CIG_JOURNAL` names) is bound back
  through the fresh `runs/` tmpfs so the protocol keeps working. A hop
  that lists `~/.cigscript/tin` or `~/.cigscript/runs` sees nothing, other
  runs' records and the tin's objects are out of its sight, and its own
  report still lands. When the registry proxy is on, its socket folder
  under `runs/` is bound back the same way, so `network: registry` hops
  reach the proxy as they always did. A guarded unboxed hop under
  `tin_guard = on` gets the same hiding.
  The inbox (`inbox/<run>/` under the
  state directory, **outside** `runs/` and so untouched by the hide) is
  the one place a hop may write: a cig started inside
  the hop has it as its own state root (`CIGSCRIPT_HOME`, `CIG_KEYS_DIR`,
  a key file of its own, the parent's settings copied in), runs as it would
  anywhere, and when the hop ends its runs are taken in as **children** of
  the run (`cig runs <id>` names them; `parent` on the child's record),
  whole: its objects move into this tin, checked against their names on
  the way (a mismatch drops the run, `E713`), its sealed objects are
  re-sealed under this machine's key, its journal's paths relocated and
  the journal re-signed. A child unburns like any run, and the parent's
  rollback undoes it through the burn protocol, as a nested run always
  was. Anything else in the inbox is dropped with a note (`E713`). `tin_guard` is `auto` (boxed hops, wherever the kernel allows;
  one note, `E712`, where it does not), `on` (every hop, boxed or not, and
  a refusal where the guard cannot be made) or `off`; `CIG_TIN_GUARD=0` is
  off for one run. Outside Linux, and where user namespaces are not
  allowed, the tin is checked (the ledger, the hashes, `cig tin verify`)
  rather than protected, and `cig doctor` says which.
  From 1.11.2 the guard also closes the other ways to the key. A key file
  named outright (`CIG_SEAL_KEY_FILE`, the CI setup) is covered with
  `/dev/null` and the variable is not passed on. From 1.17.0 CI can keep
  the key out of files and the environment altogether: `cig
  --seal-key-fd 3 run s.cig 3<key.hex` (or `--seal-key-fd 0` with the key
  piped in) reads the 64 hex characters a key file holds from that
  descriptor at start-up, closes it (stdin becomes `/dev/null`), and holds
  the key in memory only: no key file is made, and no hop, child or
  nested cig inherits it. A nested cig a hop starts finds its own key, as
  before. Programs take the same flag. Unix only; Windows names a key
  file. While the key may be in
  the OS keyring (`seal_key` is not `file`), a guarded hop gets no session
  bus: `DBUS_SESSION_BUS_ADDRESS` is not passed on, and the bus and
  systemd's private socket (named by the variable, by `XDG_RUNTIME_DIR` or
  by your uid's runtime folder) are covered. On Linux that keyring is the
  Secret Service on the session bus, which hands a secret to any process of
  yours that asks for it, and systemd's user manager on the same bus would
  start a process outside the box that could ask. A credential helper that
  needs the session bus (libsecret, `gh`'s keyring) does not work in a
  guarded hop; `cig config seal_key file` keeps the key in a file the guard
  hides and leaves hops the bus, unless `box_hide_keyring` is `on`, which
  cuts the bus from every guarded hop whatever keeps the key. A process in the hop's user namespace
  cannot open `/proc/<pid>/root` or `/proc/<pid>/environ` of your other
  processes (the kernel asks for a capability in theirs), so those are no
  way around a cover. What the guard does not do is confine the hop: it
  keeps the tin read-only and the key out of reach, and the box keeps the
  pack, but a hop that reaches other services you run (an X11 display,
  `docker.sock`, an ssh-agent, systemd's user manager while the key is a
  file, an abstract socket while it shares your network) can act through
  them. Neither the guard nor the box is a sandbox for the rest of the
  machine.
- **A record scripts cannot rewrite.** From 1.9.0 the journal is signed:
  each line's `prev` is an HMAC under a subkey of the tin's key, so a
  recomputed chain does not verify (`E760`); a journal under another
  machine's key is not tampering but *signed by another key* (`E708`,
  `--accept-unsigned`). The ledger, one MACed line per run beside the key
  (each line naming the tin it witnesses, so two state directories beside
  one key keep separate accounts),
  records where each journal ended, so a journal cut short or swapped for an
  older copy is caught (`E709`); pruning is recorded, a run removed by hand
  is a note (`E710`, `cig runs --forget`). `cig tin head` prints the
  ledger's head to keep elsewhere; `cig tin verify --head` checks it.
  `journal_sign off` writes the unsigned format 2.
- **A key that is a passphrase.** `cig config seal_key passphrase` keeps no
  key anywhere: the tin's key is derived from a passphrase with Argon2id
  (64 MiB, 3 passes) each time it is needed, for a machine with no keyring
  and no place to leave a key file. The derivation's parameters, a random
  salt and a check value (never the key) are kept as `seal.kdf` in the keys
  folder and copied beside the tin, so a wrong passphrase is refused by name
  (`this is not the passphrase this tin was sealed under`) and a restored tin
  opens with the passphrase alone; a record rewritten to cheaper parameters
  is refused. The passphrase is typed on the terminal (no echo) or read from
  `--seal-key-fd N` (`3<pass.txt`); never from an environment variable and
  never from argv. A tin that holds sealed objects and has lost its record is
  refused, not given a new passphrase. `cig tin rekey` has nowhere to write
  the new key under it and says so. Linux, macOS and the BSDs.
- **The vault.** An opt-in store that runs as its own account (`_cigtin`) and
  has no delete (#105, L7). When the account exists, every object the tin
  commits is also handed to the vault, as an open file descriptor over its
  local socket (`/run/cig-vault/vault.sock`; the vault hashes the bytes
  itself, and tells whose tin it is from the kernel's record of who is on the
  other end). The store belongs to the vault's account (`0700`), so a write to
  it as you fails, and the protocol has `store`, `fetch`, `verify`, `has`,
  `list` and `gc`, which only reports what no live run names: removing is
  `cig-vault gc --apply`, run as the vault's account through a sudo rule. cig
  talks only to a socket the vault's account owns. When the vault does not
  answer, the run goes on from the tin, says so once (`E724`), and lists what
  the vault missed in `tin/vault-pending`; the next run that finds the vault
  answering hands it over first. A tin object that is missing or no longer
  hashes to its name at restore is fetched back from the vault. `vault = off`
  never asks. `cig tin vault install|uninstall|gc|update` set it up, take it down
  (the objects stay unless `--purge --yes`), collect what no run names
  (`gc` plans, `gc --apply` removes, through a sudo rule that asks for a
  password) and swap the daemon.
- **What each platform gets.** Linux has every level: the read-only tin
  for a hop, the box, the seccomp filter, the vault. **macOS and Windows get
  user-space protection**, and the gap is stated here. On macOS no Seatbelt
  profile is applied to an unboxed hop (not built yet): such a hop can reach
  everything you can, the tin, the run records and the key folder included,
  so a hop that means harm can rewrite or delete the tin while it runs. What
  stands in for the kernel there: the owner-only mode, `PT_DENY_ATTACH`, the
  signed journal and the ledger (any rewrite is caught, never silently
  restored from), the key kept out of the tin, the vault for the objects (its
  launchd install is written and unit-tested but has not been run on a Mac
  yet), and the box, which on macOS gives a hop the overlay and a hidden pack but not
  the read-only tin mount or the syscall filter (those are Linux kernel
  features). On Windows the state directory (tin, runs, keys) gets a
  protected DACL for the user and SYSTEM alone, set when it is made and
  checked by `cig doctor` (it prints the `icacls` line that fixes it), and the
  process refuses memory reads by another process of the same user; a hop
  still writes the tin while it runs, caught afterwards the same way, and
  there is no vault.
- **Out of cig's memory.** Once a key is loaded cig blocks a debugger and
  `/proc/<pid>/mem` of the same user (Linux `PR_SET_DUMPABLE`, macOS
  `PT_DENY_ATTACH`), so a hop cannot read the key out of cig. It resets for
  every program cig starts. `CIG_ALLOW_DEBUG=1` turns it off for anyone
  debugging cig, and says so every run.

### The settings

All through `cig config <key> <value>` (or `CIG_<KEY>` in the environment);
the defaults suit someone who never changes them. The table is the whole
set that shapes the tin's protection.

| setting | values (default first) | what it does |
|---|---|---|
| `tin_guard` | `auto`, `on`, `off` | the read-only tin for hops; `auto` = boxed hops, wherever the OS allows, `on` = every hop, and refuse to run one unguarded |
| `tin_perms` | `strict`, `warn`, `off` | what a loose state directory does; `strict` refuses on a terminal and only warns in CI and containers |
| `seal` | `secrets`, `all`, `never` | what is encrypted at rest |
| `seal_key` | `keyring`, `file`, `passphrase` | where the master key lives |
| `key_reminder` | `on`, `off` | `cig doctor`'s one-time "back up your key" tip (sealed objects exist, the key never exported) |
| `journal_sign` | `on`, `off` | format 3 signed journals and the ledger; `off` writes format 2 |
| `keep_runs`, `keep_days` | `0` (keep all) | retention; every pruned run is a ledger line |
| `verify_sample` | `auto` (3), `0`, `N` | objects drawn at random from the whole tin and checked after a burn |
| `box_hide_keyring` | `off`, `on` | cut the session bus (the Secret Service) from every guarded hop, even with the key in a file; off by default because some tasks need D-Bus (with the key in the keyring the bus is always cut) |
| `vault` | `auto`, `on`, `off` | use the vault when installed (`cig tin vault install`) |

`CIG_TIN_GUARD=0` turns the guard off for one run; `CIG_SEAL_KEY_FILE` and
`--seal-key-fd N` carry the key in CI; `CIG_ALLOW_DEBUG=1` lets a debugger
attach (and says so on every run).

## The box

The tin makes a hop's changes undoable after they happen; the box makes a
failing hop's changes never happen. `proc.run(cmd, args, {box: true})`
runs the hop, on Linux, in its own user and mount namespaces, with each
pack root mounted as overlayfs over itself: the real root is the read-only
lower layer and an upper directory under the run directory takes every
write, so other programs reading the pack while the hop runs see nothing
of it. A hop that fails, or exits outside its contract, has its layer
dropped: nothing of it reached the pack, whatever the pack's size and
whether or not `touches` named anything, and the run says `layer was
dropped`. A hop that succeeds has its layer applied to the pack as native
burns, outer paths first: a file in the layer is a write (the real file's
before-bytes journaled first, sealed when it is a secret or under the hop's
`touches_sealed`), a whiteout is a delete, an opaque directory a delete,
then the directory itself (empty, when the hop left it so) and the entries
that follow, a new directory a mkdir, a link a write; each is journaled with
its before-state
exactly as `fs.write_text` and `fs.rm` are, so the run is unburnable like
any other and the record reads as native ops. The plan says what the box
was asked for, `(boxed: network registry, allow registry.npmjs.org,
contain)`: the network always, the rest where it is not the default; the
run's record keeps it, and `cig runs <id>` says it (1.17.0). It says before
the run when the box cannot be made here. It cannot where
unprivileged user namespaces are off (Ubuntu's AppArmor restricts them
since 23.10: `sysctl kernel.apparmor_restrict_unprivileged_userns=0`), on
a kernel before 5.11, on a filesystem overlayfs cannot layer over, where the
state directory itself sits on an overlay (a container's layer, or another
box: overlayfs refuses an upper directory there, so the box does not nest;
a `CIGSCRIPT_HOME` on a plain filesystem lets it be made), and on macOS,
Windows and the BSDs, which have no overlayfs; there the hop runs on the
tin as usual, with `touches` keeping what it may change, and the run says
so (`E763`). A hop's own undo (the burn protocol) is journaled for a
boxed hop too. The layers live under the run directory while the hop runs
and are removed once applied or dropped, so the record prunes as any other.
The trees hop watching never looks into (`.git`, `node_modules`, `target`,
`.venv` and the rest of that list) are bound through the overlay from the
real root: a build writes its objects where it always did, nothing of them
is journaled or undone, and the box applies the rest; a tree that is not
there before the hop is made through the box like any new directory. A run
that dies in a boxed hop leaves the layers under its record (overlayfs
makes the work directory unreadable); the next `cig run` sweeps them for
any run that is not alive, `cig unburn` removes them with the rollback, and
a rollback removes any tree a hop made whatever the modes inside it.

### Untrusted code: the box's network, PID namespace and kept layers

From 1.11.0 `box` also takes a map, for a hop whose code you did not write:

```cig
proc.run("npm", ["ci"], {box: {
  network: "registry",                 # "on" (the default), "off", "registry"
  allow_hosts: ["registry.npmjs.org"], # a name or "*.suffix" (on 443), or "host:port"
  pidns: true,                         # its own PID namespace (the default with the box)
  apply: "on_success",                 # "on_success" (the default), "ask", "never"
}})
```

- **The PID namespace.** The hop is pid 2 under an init of cig's (pid 1
  inside), with the namespace's processes alone in `/proc`: it cannot see,
  signal, trace or read cig. Each process dies with its parent, so a cig
  that dies takes the whole namespace with it, and a layer is applied only
  by a live cig after the hop. The layer a dead cig left is dropped by the
  next `cig runs`, which says so; the run's earlier burns unburn as ever.
- **The network.** `off` is a namespace with `lo` alone and an empty
  `/etc/resolv.conf`: a connection anywhere fails at once, a lookup has no
  one to ask. `registry` is the same namespace with one way out: a
  forwarder inside on `127.0.0.1:38080` (`HTTP_PROXY`, `HTTPS_PROXY`,
  `npm_config_proxy`, `PIP_PROXY`, `CARGO_HTTP_PROXY` and friends point at
  it) relays to cig's CONNECT proxy outside, which allows `allow_hosts`,
  resolves them itself, counts the bytes, and refuses and records the rest
  (`E771`, one note per host; the events in `runs/<id>/events/<hop>.jsonl`).
  An entry is `host:port` exactly, or a name (or address) alone or
  `*.suffix`, which mean port 443; a name admitted by a wildcard that
  resolves to an address on this machine or its network (loopback, private,
  link-local) is refused, so a name someone else controls cannot turn the
  proxy on a service here, while an entry that names a host or address
  exactly is taken as given. The proxy's socket sits in a folder the hop
  cannot write (`proxy/` under the run, read-only inside the box whatever
  the guard manages), since the forwarder connects to it by path. A tool
  that ignores proxies has no network at all. A network of its own asked
  for where the box cannot be made is a refusal (`E777`), not a fallback:
  running code you do not trust unprotected to check it defeats the point.
- **The watch.** `box: { watch: true }` reports what the hop does as it
  does it: a file opened for writing (`open`, with `mode: "write"`), every
  `connect` and `sendto` with an address (`host` and `port`, or the Unix
  socket's `path`), every `exec` (`path`, `argv0`). `watch: "reads"` adds
  every file it opens. One JSON line each in the hop's event log
  (`runs/<id>/events/<hop>.jsonl`, the file `$CIG_EVENTS` names in the
  hop's environment), `{t, pid, call, path | host, port, mode, exe,
  result}` with `result: "seen"`, and the list of them is `r.events`. The
  mechanism is a seccomp filter in the hop that answers `USER_NOTIF` for
  those calls and allows the rest, so an ordinary call costs one filter
  run; a thread in cig reads each notification, writes the event, and
  lets the call go. The filter is installed last, after the mounts and
  the contain filter, and a different architecture is killed as under
  `contain`. **The watch is for seeing, not for enforcing:** a path read
  out of another process's memory can change before the call uses it, so
  nothing here is a boundary. The boundaries are the namespaces and the
  mounts, which have no such race; the watch says what was tried, the
  mounts see that it did not work. Where the kernel has no user
  notification (before 5.0, or a container that forbids it) the same calls
  are traced with `ptrace` (cig seizes the hop; it stops at the filter's
  trace answer): the same events, slower, and one note says so (`E779`).
  A watch that was asked for and cannot be had either way refuses the hop
  (`E777`), never runs it unwatched. A contained hop always has the part
  of the watch that answers io_uring: `io_uring_setup`, `_enter` and
  `_register` return `EPERM` and leave an event with `code: "E776"` (a note,
  `E776`), since their operations pass no call the watch could see; where
  not even that part can be had the refusal stands with no event.
  Windows and macOS have no seccomp: the box refuses `watch: true` and
  `watch: "reads"` there before it starts, since the mechanism is Linux's
  alone (`#106`, `#105`). `cig doctor` has a `box-watch` row that says
  which route this machine has (user notification, ptrace or neither).
- **Decoys and `pass_reads`.** `box: { decoys: [...] }` lists credential
  paths (`~/.ssh/id_*`, `~/.aws/credentials`, `.env`, a browser store)
  the box should fake. Each name resolves against the caller's home
  (`~/` is expanded; a path that resolves outside the home is dropped,
  and symlinks are not followed). For every resolved path the run's
  scratch holds a realistic fake carrying a marker unique to this hop,
  and the box bind-mounts the fake read-only over the real path inside
  its own mount namespace, after the overlays and before the hide step,
  with the same retry-on-ENOENT logic the covers use: a path missing
  at mount time has nothing to protect and is skipped; a bind that
  fails for any other reason refuses the hop. **The mount is the
  boundary.** The real file is unreachable by any route in the box —
  a symlink made in the pack, an `openat` with a dirfd of the parent
  directory, `/proc/self/root/<path>`, the legacy `open` syscall, a
  path the hop rewrites after the supervisor reads it — because the
  inode at the path is the decoy's. The real file is never bound
  anywhere in the box. The watch's supervisor still sees every open
  and writes an `E773` event (`code: "E773", result: "decoy"`) for
  each read of a decoy's path; a read reaching the decoy through a
  symlink lands on the mount all the same but may not match the
  supervisor's literal path check, so the mount, not the event, is
  the security guarantee. `box: { pass_reads: { "<path>":
  "<program>" } }` keeps one program (resolved to `/proc/<pid>/exe`
  at notification time, with ` (deleted)` stripped) able to read the
  real file: the supervisor opens the real file from cig's side of
  the namespace boundary, outside the decoy mount, and hands it
  through `SECCOMP_IOCTL_NOTIF_ADDFD` with the `SEND` flag (Linux
  5.14+, atomic add-and-answer). Every other reader sees the decoy
  through the mount, and the supervisor records `E775`. `pass_reads`
  is refused at plan time on a kernel older than 5.14, on the ptrace
  fallback (`CIG_WATCH_ROUTE=ptrace`), on a program not on `PATH`,
  and on a multicall binary (busybox, toybox) whose `/proc/<pid>/exe`
  is shared across applets: it names a binary, not an applet. The
  program is canonicalised at plan time so merged-usr symlinks
  resolve to the one file the supervisor will see. Fail closed: a
  stale notification id, a decoy the supervisor cannot open, or an
  ADDFD refused for any other reason falls through to `CONTINUE`,
  and the decoy mount still shadows the real file (no `EPERM` path
  for the hop). A write open (`O_WRONLY`, `O_RDWR`, `O_CREAT`,
  `O_TRUNC`), an `O_DIRECTORY`/`O_PATH` open, and any open from a
  reader other than the allowed program all `CONTINUE`: the read-only
  bind mount answers them (`EROFS` for a write, the decoy for a
  read), so `npm login` still writes an rc file into the hop's layer
  rather than the host's. The decoy mount is remounted with the
  source's locked flags (`MS_NODEV`/`MS_NOSUID`/`MS_NOEXEC`/`MS_NOATIME`
  and friends), plus `MS_NOSUID|MS_NODEV|MS_NOEXEC`, since a bind
  remount in a user namespace that drops a locked flag refuses with
  `EPERM`; a failed remount refuses the hop (the boundary is only as
  good as the read-only bit). The watch's mode widens to `Reads`
  whenever `decoys` or `pass_reads` is non-empty, even without
  `watch: true`, so every open round-trips to the supervisor; it is
  for seeing, not performance, so tune hops under decoys accordingly.
  The real file descriptor the supervisor hands into the box is a
  plain fd: a sibling process in the hop with ptrace or
  `/proc/<pid>/fd/<n>` access to the allowed program can reach it
  (ordinary `pidns` and user-namespace confinement are what keeps
  that in-pack), and the allowed program keeps the fd across `fork`
  and may pass it to siblings itself; `pass_reads` is for a
  cooperating program, not an adversarial one. A supervisor match
  is an exact path string: a `pass_reads` program that opens the
  file through a relative path (`./.npmrc`), a symlink that
  rewrites the string, or a dirfd-relative name will match the
  mount (decoy, safely) but not the supervisor, so the allowed
  program must open its file by the absolute path given.
- **No burn protocol for an isolated hop.** A hop with a network of its own
  is code its caller does not trust, so it is given no `CIG_JOURNAL`: an
  undo it declared there would be a command cig runs later, outside every
  namespace, as you. Its changes come back with its layer, which is exact
  anyway.
- **Kept layers.** `apply: "never"` runs the hop and holds its layer back:
  nothing reaches the pack, the hop's result carries `layer: "<run>/<hop>"`,
  and the run says so (`E780`). `apply: "ask"` shows what the layer would
  change and asks at the terminal; away from one it keeps. `cig box list`
  names kept layers; `cig box apply <run> <hop>` puts one in as a run of its
  own, journaled with its before-images, so `cig unburn <that run>` takes
  it out again; `cig box discard <run> <hop>` drops one. An unburn of the
  run a kept layer belongs to drops it too: the base it was made against is
  gone. The record that keeps a layer lives under the run's `kept/`, not
  beside the layer, where the hop could have planted one.
- **A copy for another tool, in the tin.** `cig tin keep <file> --label <l>
  [--name <n>]` keeps a sealed copy of a file under the caller's label, and
  `cig tin give --label <l> --name <n>` prints it back. Each keep is a line
  in the ledger, so a copy deleted from the tin (the record or the object)
  is missed: `give` exits 4 and says when it was kept, where a name never
  kept exits 1. `cig tin gc` leaves kept copies alone. cig-orchestrator
  keeps the last blacklist it verified and its hook's entry there, so
  deleting the file they back does not take them out of force.
- **A key for another tool's records.** `cig tin mac <file> --label <l>`
  prints a MAC over the file under a subkey of the tin's key derived for
  that label; `--check <hex>` verifies one. cig-orchestrator signs its trust
  store with it: a hop in the box cannot make such a MAC under the tin's
  key, because the key folder is empty there, so an approval a script
  writes for itself verifies nowhere.

### Rehearsing code you did not write: `contain` and `expect`

From 1.12.0 a hop can be run so that everything it writes is a layer cig
reads afterwards, and nothing else on the machine can be written at all:

```cig
stick r = proc.run("npm", ["ci"], {box: {
  network: "registry", allow_hosts: ["registry.npmjs.org"],
  contain: true,                       # everything it writes is a layer
  expect: ["node_modules/**", "package-lock.json", "~/.npm/**"],
  apply: "never",                      # a rehearsal: judge it, then decide
}})
for u in r.outside { exhale u.path + " (" + u.kind + ")" }
if r.outside.is_empty() { proc.apply_layer(r.layer) } else { proc.discard_layer(r.layer) }
```

- **What `contain` does.** The pack's roots are layered as in any box, and
  nothing passes through to the real disk (`.git`, `node_modules` and the
  rest are layered too). Your home gets a layer of its own, mounted on the
  home itself, so a write to `~/.bashrc` lands in the layer whether the hop
  names it through `$HOME` or by its full path; the pack's roots and the
  state directory are put back over it. The hop's temp is the box's
  (`TMPDIR`, and `/tmp` itself unless something cig needs lives there).
  Then the whole tree goes read-only in one call (`mount_setattr`), and
  only the layers and the temp are made writable again: a write anywhere
  else fails (`EROFS`). The hop gets a `/dev` of its own (the plain devices,
  a pty instance of its own, a fresh `/dev/shm`; no input devices, cameras,
  sound or disks), System V IPC, a host name and a cgroup view of its own,
  a session of its own (no controlling terminal), `no_new_privs`, and a
  syscall filter: `socket` for the internet and netlink only, so no Unix
  socket is opened (no session bus, no systemd manager, no `docker.sock`,
  no agent), while `socketpair`, which child pipes use, works; no new user
  namespace; no io_uring, ptrace, other processes' memory or descriptors,
  kernel keyrings, BPF, performance counters, userfaultfd or mount calls;
  only this machine's own architecture. The key folder is empty and the
  state directory read-only in the hop's view, as with the guard, which
  `contain` brings with it whatever `tin_guard` says.
- **What it asks for.** Linux 5.12 or later, x86_64 or aarch64, a user that
  is not root (a root hop would keep its capabilities and could make the
  rest writable again), `network: "off"` or `"registry"` (the machine's
  network would reach services on this machine) and the PID namespace.
  Where any of it cannot be had the hop is refused (`E777`), never run
  unprotected.
- **`expect`.** Globs under the pack root, or starting `~/` for the home;
  `*` stays within one folder, `**` crosses them. After the hop, cig reads
  its layers and reports every change no glob names (`r.outside`, each
  `{path, kind}`: `write`, `link`, `delete`, `replace`), and whatever
  `expect` says, a link into your home that `expect` does not name
(`link-out`; a link to a system path, such as a venv's python, is fine), a set-id file
  (`setuid`) and a folder that cannot be read (`unreadable`; a hop cannot
  hide its writes behind its own modes). One note names the first few
  (`E781`). `r.changed` counts what was written and removed, in the pack and
  in the home; `r.refused` lists the hosts the proxy refused. Under
  `contain` a hop that changed what it was not expected to is held back
  rather than applied, whatever `apply` says.
- **Evidence.** A rehearsal (`apply: "never"`) or a contained hop keeps its
  layer even when the hop fails (a non-zero exit outside its contract, a
  timeout): the error's value carries `layer`, `outside`, `refused` and
  `changed`, so what it did can be read.
- **Applying in the same run.** `proc.apply_layer(r.layer)` applies a layer
  this run kept, as native burns journaled with their before-states, so
  the run unburns it like any other; only while the layer still holds
  exactly what it held when it was judged (a digest of every change is
  kept with it), and `E782` otherwise. `proc.discard_layer(r.layer)` drops
  one. The home layer is never applied with it, only by name:
  `proc.apply_layer(r.layer, {home: ["~/.cache/**", "~/.config/tool/**"]})`
  also places the home writes those globs name (a tool's cache, its own
  config), checked against a digest of the home layer taken when it was
  judged (`E782` when it changed). They are outside the pack, so they are
  placed as they are, not journaled, and named in the result's `home`; the
  rest of the home layer goes with the layer.
- **`quiet: true`.** A script that reads the layer, `outside`, `refused`
  and `changed` itself and says what they mean in its own words (a guard
  rating what a package did) leaves out cig's own lines about the layer:
  the `E781` and `E780` notes, `applied` and `dropped`. The result, the
  layer's fate and the journal are the same as without it.
- **A cig inside.** A cig started in a contained hop keeps a throwaway state
  in the box's temp; nothing of it is taken in as a child run (its records
  could name any path with any before-image), and it could not have
  written outside the layers anyway.
- **Where it lives.** The home layer and the temp sit in a scratch folder
  outside your home and the pack (`/var/tmp/cig-box-<uid>-<run>-<hop>`, the
  temporary directory where there is no `/var/tmp`), made fresh and yours
  alone. It goes when the layer is applied or discarded, with an unburn of
  the run, with `cig runs --prune`, and for a cig that died, with the next
  sweep.
- **What it does not do.** `contain` stops writes, not reads: the hop can
  read every file you can, secrets included, and with `network: "registry"`
  its way out is the registries you allowed (publishing to one with a token
  of its own is still a way out). A mount under your home other than the
  pack's roots and the state directory is read-only to the hop, not
  layered. The temp and `/dev/shm` are scratch, not evidence. A stage that
  hands its work to a daemon (a container build) does that work outside
  the box, where nothing here sees it. Kernel exploits and root escape
  namespaces.

## The tin parcel

`cig parcel` carries one run. `cig tin parcel` carries the whole tin, as a
backup that is checked on the way out and again on the way back.

```
cig tin parcel [--to <dir> | --git [<ref>]] [--since <parcel>] [--repo <dir>]
cig tin unparcel <dir> | --git <ref> [--repo <dir>]
```

A parcel is a folder (default `cig-tin-parcel-<date>`, always new, never
merged into another) holding every live run's record and journal under
`runs/<id>/`, the objects their before-states need under `tin/objects`,
`tin/recipes`, `tin/packs`, `tin/sealed` and `tin/keeps`, the ledger as `ledger.jsonl`,
and `manifest.json`: the SHA-256 of every file, the ledger's head, the
state directory it came from, and the parent parcel it builds on.

- **Incremental.** With `--since <parcel>` a folder parcel carries only the
  objects the parent does not hold and names the rest as inherited, so a
  second backup takes seconds. A plain object is named by its hash and is
  not read again when the parent holds that name; a sealed object is
  always read, since a rekey rewrites it in place. The manifest records
  the parent's location and the SHA-256 of its manifest; restoring finds
  the parent where it was, or beside the child, and refuses a parent that
  is not the one the child was built on.
- **Git is opt-in.** Nothing is written to git unless `--git` is given.
  `--git [<ref>]` writes an orphan commit (no parent, no branch) under
  `refs/cig/backup/<ref>` (default: today's date) in the repository the
  current folder is in, or `--repo`. A name outside `refs/cig/backup/` is
  refused, an existing ref is never moved, and the repository's index and
  work tree are not touched. A git parcel is always a whole tree: git
  stores an unchanged blob once, so only new blobs cost anything. Sealed
  objects are copied as they sit, ciphertext, and never opened: a pushed
  ref shows no secret. Keep the tin's key (`cig tin key export`) apart
  from the parcel.
- **Verify before write.** `unparcel` hashes every file against the
  manifest, refuses a file the manifest does not name, checks each run's
  journal chain and the ledger's chain (with the tin's key) and that every
  object a journal needs is in the parcel, its parents, or the tin. Any
  failure is E722 and nothing is written.
- **Never overwrites a different run.** A run that is here with the same
  journal is left alone (so unparcel can be repeated); one with another
  journal, a sealed object or kept copy with other bytes, or a ledger with
  another history, is E723 and nothing is written. A ledger that is a
  prefix of the parcel's is extended; the parcel's older one is kept out.
- **Another state directory.** Runs restored into a state directory other
  than the one that wrote the parcel read their tin paths through a path
  map, as an imported run does. The ledger's lines still name the origin
  tin.
- **`--json`** on both: runs, objects carried and inherited, bytes, the
  parent, the manifest's digest and the ledger head; for a restore, what
  was written and what was already here.

## The parcel

A run's undo lives on the machine that ran it: the record under
`~/.cigscript/runs/<id>/`, its snapshots, and the tin objects it refers to.
`cig parcel <run>` writes them as one file, `<run>.cigparcel` (a gzipped
tar): `run/` with the record, the journal and the after-state and every
snapshot; `tin/` with every object, recipe, chunk, pack and sealed object the
journal refers to, and nothing another run holds; `git/` with the bytes of
every blob git held for the run, carried whole so the other machine needs
no repository; and `manifest.json` naming each file's SHA-256, the cig
that wrote it, the pack's roots (each with a name, its last component) and
the working directory. The manifest is at most 64 MiB (a parcel of some
400,000 files): `cig parcel` does not write a larger one, and a parcel
whose manifest says it is larger is refused before a byte of it is read.
`cig unparcel <file>` checks every file against the
manifest before it writes anything, and a byte changed refuses the whole
parcel (`E762`); every root must be mapped to a place here (`--root
build=/srv/app/build`; `--show` lists them, `--cwd` sets the working
directory when it cannot be told from the roots, which it can when a root
sits under it by the same relative path); sealed objects this machine's
key does not open are refused unless `--allow-sealed-missing`. The objects
go into the tin (a content-named one already there is kept when it hashes
to its name), the run among the runs, and its record says where it came
from and how its paths map (`imported`). The journal itself is never
rewritten, so its chain still verifies; the record's map is applied as it
is read. From then on `cig runs <id>` lists it as imported and
`cig unburn <id>` works here, with the usual drift check (`E704`) against
this machine's files. A parcel written from an imported run carries that
run's map too (`prior` in the manifest), so a run can go from A to B to C:
C's import composes the maps, and a journal that names A's paths, and B's
where B appended to it (an unburn, a give-back), reads through one map.

## Adopting another tool's transaction

`ciginstaller update` keeps its own write-ahead journal, under
`<home>/installer/txn/<id>/`: `journal.jsonl` and the files it saved first
under `saved/`. The installer never links cig's crates or keyring, so it
cannot write a record cig would accept, and cig does not read its folder
behind its back. You hand the folder over:

    cig runs adopt <home>/installer/txn/<id>     # prints the run's id
    cig unburn <id> --dry-run                    # what would be put back
    cig unburn <id>

Two steps, on purpose. Adopting writes only cig's own state directory (a run
folder and a ledger line); the command that changes the installer's home is
the ordinary `cig unburn`, with its dry run, its checks and its codes.

Adoption refuses before it writes anything:

- the transaction must have **committed**: its journal ends in a `commit`
  line. One that is still open, was cut off mid-line, or was rolled back is
  `E716`.
- every saved file is checked against the sha256 the journal recorded. A
  missing, replaced or edited one is `E717`, and so is a journal that names a
  saved copy outside its own transaction.
- every path is confined to the installer home the folder lives in (the
  folder is `<home>/installer/txn/<id>`, and that names the home). A path
  outside it, with a `..` in it, or reached through a link is `E718`, and the
  whole transaction is refused: a profile file the installer edited in the
  user's own home is the installer's to roll back (`ciginstaller rollback`).
- a folder that is not a transaction, a journal that does not parse, or one in
  a newer format than this cig reads is `E719`.

What it writes: each saved file is copied into the run's `snapshots/`, and its
hash is checked again on the copy; the journal is written by cig's own journal
(chained, and signed under this machine's key like any run's); `run.json`
names the origin (`imported.from`, and the transaction under
`imported.foreign`); the journal's head goes into the ledger as an `origin`
line under cig's own seal. `cig runs` lists the run as `ciginstaller: <label>
[txn <id>]`, and `cig runs <id>` shows where it came from. Adopting the same
transaction twice is one run: the second says `already adopted` and prints the
same id.

How the installer's ops become cig's, so the existing restore does them:

| installer op | in the run | `cig unburn` |
| --- | --- | --- |
| `mkdir` | a mkdir | removes the folder |
| `link` | a copy | removes the link, or puts back the file it replaced |
| `write`, `block` | a write | puts back the saved bytes |
| `delete` | a delete | puts back the file, folder tree or link |
| `move` | a move | moves it back; a toolchain's `.partial-` directory flip removes what arrived, as the installer does |
| `flip` | a write of `installer/shim-index` | puts back the saved index (or removes it, on a first install) |
| `store` | (nothing) | an object is content addressed and may be in use by another receipt; it stays, and `ciginstaller gc` reclaims an unused one. The run's record counts them. |

A file that replaced another is restored as a new file, never written in place:
the installer's links share an inode with the store object, and writing the old
bytes through one would change the object.

Close the installer first: `cig unburn` does not take the installer's lock, so
an `update` running at the same time would meet a home changing under it.

## What it can't undo, and says so

The irreversible label is the honesty guarantee. It is the one thing that
must never be wrong, because the whole model is trusted through it: a plan
that says *reversible* is a promise the kernel can keep, and a plan that says
*irreversible* is the kernel refusing to launder what it cannot watch. Both
are written before the effect and shown in the plan, the run record and the
rollback report ("cannot undo"). What the label covers:

- **No sandbox.** A script can read anything the user can read, and a burn can
  run any program. The kernel makes effects explicit and reversible where it
  performed them itself; it does not confine untrusted code.
- **No rollback of what processes did, unless you say how.** A hop is
  journaled as irreversible; inside a pack the files it created are removed
  on rollback. What it modified or deleted comes back too when the hop said
  it might touch them (`touches: ["src/**"]`): those files' before-bytes
  went to the tin first. The rest is listed; inside a `burn { } unburn { }`
  block the compensation is the undo and the label says `compensated`.
  Prefer `fs.rm`, which the kernel can undo on its own.
- **Cross-run consistency is checked, not guaranteed.** When a run finishes,
  the kernel records what it left behind (`after.json`: the state of every
  path it touched; a file by hash and size, a directory by a fingerprint of
  its entries' names, kinds, sizes and modification times, so a file you
  added to a directory the run created counts as a change and is not swept
  away with it, while an edit that keeps a file's size and puts its time
  back is not seen). `cig unburn` compares
  that with the disk now and refuses
  with `E704` when anything changed since, naming the later run that touched
  the path when there is one, so runs are unburned newest first; `--force`
  restores over the newer content anyway. `cig unburn --dry-run` prints the
  plan with a *changed since* column. A run that predates after-state records
  says "unknown" and is allowed.
- **Snapshots are plain copies**, under your home directory, except for
  secrets, which are sealed (above): a secret-shaped name, a `.cigseal`
  entry or `{sensitive: true}` keeps the before-bytes encrypted at rest. Prune
  the rest with `cig runs --prune` if it holds anything sensitive the list
  did not know. Snapshots keep the full mode (setuid, setgid and sticky bits
  included), and a restored tree keeps the mode of its root.
- **Restores are atomic where they can be.** A file comes back beside its
  destination and is swapped in, so a failure half-way leaves what is there
  untouched; on Unix a file that has other hard links is restored in place
  instead, so every name sees the old bytes. A file the run moved across
  filesystems is copied back the same way, and when a move back fails the
  only copy is kept, never removed. What a rollback could not restore is
  recorded on the run (`rollback_incomplete`; `cig runs <id>` lists the
  failures), a plain `cig unburn <id>` then retries those alone with the
  rest left as it is (`--force` retries the same entries with the
  changed-since checks overridden, and never redoes what a pass put back), and
  `cig unburn` refuses to start when it could not record itself.

## What a run says of its tiers: `cig run --explain-tiers`

After the run, on standard error: the engine and why, the native code it
had or why it had none, how the timing of the script with and without it
stands, a line for each function that was warm in the run or has native
code, and what comes next. Everything is read when the script's work is
done and before the run keeps or starts anything, so it is of that run
and not of what the run leaves behind; only the timing has this run in
it. A run without the flag reads none of it.

With `--json` the same is one object on standard output, after the run's
own object:

| key | what it holds |
|---|---|
| `tiers.script` | the script as it was named |
| `tiers.engine.ran` | `vm` or `tree` |
| `tiers.engine.module` | `kept` (the tin had the module), `lowered` (this run made it), or null |
| `tiers.engine.why`, `.text` | a word for the reason (`kept`, `lowered-short`, `lowered-waits`, `lowered-asked`, `started-over`, `long-first`, `long-second`, `long-stream`, `refused`, `asked-tree`, `no-check`, `auto-lower-off`, `no-module`, `compiled-bytecode`, `compiled-script`) and the sentence |
| `tiers.native.state` | `loaded` or `none` |
| `tiers.native.why`, `.text` | a word for the reason (`loaded`, or `came` where the run took it while it ran; or `tree-walker`, `module-not-kept`, `not-this-machine`, `raised-rights`, `turned-off`, `recorded`, `another-cig`, `another-compiler`, `refused`, `warm-off`, `profile-off`, `not-sampled`, `no-warm-function`, `no-profile-kept`, `not-settled-first`, `not-settled`, `profile-not-written`, `not-hot-enough`, `no-compiler`, `judged-nothing`, `judged-failed`, `tried-out`, `trying`, `not-started`, `drawn-without`, `timed-slower`, `bytecode`; `stream`, `dry-run`, `compiled`) and the sentence |
| `tiers.native.bodies`, `.entries` | a loaded entry's loop bodies and typed entries |
| `tiers.native.functions`, `.bytes`, `.made`, `.compiler`, `.from` | the functions with native code, the length of the code, the time the entry was made at or before (RFC 3339: its file's time, which a load moves forward once a day), the compiler's version line, and `own-runs`, `another-profile` or `no-profile`; absent where another entry took its place during the run |
| `tiers.native.asked` | the questions the run asked a compiler while it ran, where it asked any: `at` (the steps it had counted) and `took` (the steps it had counted when it took native code for an answer, or null); why it asks is [decision 0015](decisions/0015-native-code-comes-while-the-script-runs.md) |
| `tiers.native.began_on` | with `came`, where the run began on native code the tin had: the `bodies` and the `entries` of that. The steps of `.steps` are of both |
| `tiers.native.entered`, `.steps`, `.closed` | in this run: the functions whose loop body was loaded, the steps those bodies counted, and the ways in they gave back to the bytecode where their guesses failed |
| `tiers.native.unloaded` | the loader's own reason, where native code the run was given did not load (the system refused the mapping, or the code is damaged): the first of the run. Absent where all of it loaded and where the run asked for none |
| `tiers.timing` | null where the run found no native code, or found some with the `warm` setting off and nothing decided; else `state` (`checking`, `trial`, `faster`, `same`, `slower`), `run` (`native` or `bytecode`: what this run was told to run on), `timed` (whether its time counts), `native_runs`, `bytecode_runs`, `held_to` (what the runs with native code are held to: whole `runs` on the bytecode, `parts` of themselves for which it was off, the `beginning` of a run that got it on its way, or null where there is nothing yet), `ratio` (the native code's time over the bytecode's; null before a verdict), `decided` (RFC 3339, or null) and `text`; what decides is [decision 0012](decisions/0012-a-scripts-runs-decide-its-path.md) |
| `tiers.functions[]` | `index`, `name`, `line`, `samples`, `steps` (on the bytecode: `samples`, which is what the samples of the function count, times 2,039), `body` (`ran`, `loaded`, `not-entered`, `unused`, or null), `native_steps`, `entries`, `closed`, `leaves`, `held` (`lost`, `closed`, `left`: what the kept profile holds against it from earlier runs, or null) `tried` (what the run found when it had the function on its native code and on its bytecode in turns: `at`, the steps it had counted then, `ratio`, its time with the native code over its time without, and `given_up`; or null), `refused` (for a function the compiler's rule gave no native code and a run tried all the same, [decision 0023](decisions/0023-a-function-the-rule-refused-is-tried.md): `stands`, one of `faster`, `not-faster`, `unanswered`, `cannot`, `kept-faster`, `kept-not-faster` and `waits`, with `ratio` and `at` where this run measured it; or null) and `text` |
| `tiers.next[]` | `what` (`lowered-after-next`, `lowering`, `lowered`, `module-kept`, `profile-kept`, `profile-changed`, `asked`, `asked-during`, `asked-again`, `trying`, `dry-run`) and `text` |

The sentences are for people and may be worded otherwise in a later
release; the words and the keys are what a program reads.
