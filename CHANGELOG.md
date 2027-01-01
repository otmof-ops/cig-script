# Changelog

All notable changes to CigScript. The format follows Keep a Changelog; the
project follows semantic versioning.

What a 1.x release may change about a script that ran on the release before
is written down in [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md). From
1.26.0 on, a released section sorts every entry under one of the headings
below and uses no other. A reader with scripts finds what can reach them
under the first four, and can skip the rest:

- `### Fixes that change what a script did`: a fix where cig did something
  else than its documents said. The entry says what cig did before.
- `### Now refused`: an error for a script that ran before, because that run
  was unsafe (a burn outside its pack, a journal that could not be undone).
  It is a security fix, and the entry says so.
- `### Deprecated`: something a later major version takes away. It warns
  from this release on, and keeps working in every 1.x.
- `### Messages`: other words for something cig says. Codes, kinds and
  positions stay.
- `### Added`: a function, a method, a statement, an option, a command.
- `### Performance`: time, memory and start-up, and their measurements.
- `### Fixed`: a fix that changes no script that ran without error: a
  crash, a command of cig's own, a build, a release asset.
- `### Internal`: tests, CI, tools, and what the family's other products
  build against. Nothing a user of `cig` sees.

"Unreleased" is sorted when its release is cut. A script of the corpus that
runs differently on a release than on the one before has a row in
`tests/release_corpus.toml` that names its entry here and its heading, and
the release does not publish without one (`tests/release_corpus.rs`,
`tests/docs.rs`).

## Unreleased

- **Compiled programs hold 40% less memory and take 4% fewer cycles** (#388, decision 0014). What
  only machine code calls had no profile in a release of cig, and lay all over the binary: a compiled
  Sieve had 3.5 MB of it in memory to run 750 KB. A release builds a compiler for itself first now.
  Programs of machine code train it beside the scripts, and what they come to lies together, right
  behind what a start does. What the training never ran lies apart, and the constants lie by who
  reads them. Over 49 programs the peak is 0.60 of what it was and the cycles 0.96: Sieve of Are We
  Fast Yet holds 2.2 MB and had 4.5. A start of `cig run` holds 1.2 MB and had 1.7. That goes for the
  static releases for Linux, on x86-64 and on 64-bit ARM.
- **cig is 10.8 MB, and was 15.8** (#388, decision 0059). So is every program that `cigcompile build`
  makes. Half of a release's code is for what hardly any run does, and the scripts that a release is
  trained on never ran it. That part is packed in the file now, and the tables that are read when
  something panics. They keep their addresses, and a block of 64 KB comes out when a run first comes
  there, which costs 120 microseconds. A start never does. No page can ever be written and run. Where a
  system lets nothing run that a program has written, cig says so (`E811`). That goes for the
  static releases for Linux; on ARM cig is 9.9 MB for 13.8. A build of one's own packs
  nothing.
- **A release is trained with scripts that change files** (#388, decision 0059). Nothing in the
  training ever wrote over a file that was there, put a failed run back, or was longer than 273
  lines, so what cig does then was compiled as if it never ran. `scripts/training` has three scripts
  for that.
- **What was relocated can't be written any more in a static cig** (#388, decision 0059). 277 KB of
  pointers, tables of functions among them, could be written as long as cig ran, in the static
  releases for Linux and in every compiled program. Their headers ask that they can't (RELRO), and
  `cigcompile audit` reads it there, but on musl nobody did it. cig does it itself now, before
  anything else runs.
- **cig is 2.3 MB smaller, and so is every compiled program** (#388, decision 0014). The linker's
  table of the names of cig's functions was a seventh of the file. They're there for crash reports,
  and a release on Linux has them packed now: 0.19 MB, in a section that's never loaded and that a
  cig reads when it has crashed. A profiler wants a build of one's own.
- **A variable that nobody shares needs no cell** (#388, decision 0019, section 6). A row of a body
  names the instruction that would give it one. The runtime takes the value out of the cell before
  such a body is entered, and puts it into one where that stops. (Internal.)
- **Native code needn't make a function for one call** (#388, decision 0019, section 6; interface
  22). Where a body has a call in place that is handed a function, and nobody in there reads a value
  of it, the body makes none. Rows behind those of the calls say which registers would have it, and
  the runtime makes it where it makes the frames. `cigscript::walks` says of a loop whether it may
  walk its list itself when the functions in some registers are known (decision 0039, section 6).
- **A program that has just outgrown the first 4 MB of its heap holds 2 MB less** (#388, decision
  0055). In the static builds those are in small pages, and what comes behind them was in huge ones
  of 2 MB. The allocator takes half a megabyte of addresses for each size of block from 8 to 64 KB,
  so a program with blocks of nine sizes had a huge page for the ninth, however little it held.
  Now the first 2 MB behind them go by what begins them. Five of the ten everyday programs hold 2 MB
  less of their 9 to 12, and none of those takes longer.
- **A list or a text that grows comes in whole** (#388, decision 0055). Where the heap has small pages
  a new block took a page fault for each 4 KB of it, 5,000 cycles each. What moves as it grows has its
  memory by one call to the system now, from 16 KB on. Over eight short programs that's 0.98 of the
  cycles, and `words` and `strings` take 0.95. And up to three times 2 MB behind the heap's head may be
  in small pages instead of one: compiled programs hold 0.95 of what they held, a grouping of records
  5.9 MB for 8.0.
- **Functions call each other for less in machine code** (#388, decision 0053). A call hands over
  what the caller has in registers, and the registers and records of a run lie where they stay
  until it's over, so nobody asks where they are. cig reserves up to 171 MiB of addresses for
  that, and no memory for them. Under `ulimit -v` it's 16 MiB, or a 64th of the limit if that is
  more, and a program that needs all of its limit but for that much may be refused memory now that
  it got before. Windows counts what a process could write to: 16 MiB for a run there, and 128 KiB
  more for each builtin that runs a function inside of another.
- **The board can be objected to, and says what it can't read** (#388). `bench/field/objections.toml`
  has everything that was ever said against it, a cell has a `?` until that's settled, and
  `field.py again PROGRAM SIDE` measures a cell once more and says whether it agrees. Of energy,
  which GitHub's machines don't tell, the head of a board says that it's measured privately.
  (Internal.)
- **A piece of a text is taken with fewer questions** (#388). `t.slice(i, j)` asked twice what kind of
  thing it was given and how the text counts its characters. Where both ends are whole numbers and
  the text is known to be one byte a character, it goes straight there: 170 instructions less of 520
  for a short piece. Json of Are We Fast Yet, which cuts its input into tokens, takes 0.94 of its
  cycles.
- **`[0].repeat(n)` works its count out first** (#388). Machine code can make the list with room for
  all of it then, and not a list of one that is made again for the others. It holds for a list with
  one constant in it, where nobody can see which came first. With cig-compile's half a loop that
  makes rows of a computed length takes 0.79 of its cycles, and Storage of Are We Fast Yet 0.97.
- **Both engines say the same of where an error was** (#388, decision 0052). In `"x" >> int >> str`
  it's `int` that fails. A script's first runs, on the tree walker, marked the whole pipe, and later
  ones, on bytecode, the function. Both mark the function now, where that's all there is to the right
  of the `>>`. And a line that is too long to be printed (`E514`) is marked at its `exhale`, where the
  first runs had the value that was the last straw. A random program found it.
- **The first run on a machine has its machine code sooner** (#388, decision 0015, section 3). Where
  no compiler is known yet, a run waited until the compiler had hashed its own file to say which one
  it is, while `cig` hashed the same file beside it. Now the compiler is told which file was
  started, and says so if it's that one: 2 ms and not 13. It's asked for the code right then, and
  `cig`'s own hash goes on beside that. First runs that last until their machine code comes take
  0.76 of the time on x86-64 and 0.85 on aarch64, and shorter ones 0.92 and 0.99. This needs a
  `cig-cherry` that takes `--versions --file`; an older one is asked as before.
- **`m[k] = v` finds its key as a read does** (#388, decision 0034). Where the script had worked the
  key out and the map had it already, the store looked for it in the tree of shapes each time. Now
  the keys of such maps are put side by side at the first store, and the interpreter's fast loop
  makes the store itself.
- **A board of the field can be about any language** (#388). `field.py board --about node` makes the
  same three files with Node.js looked at and cig among its rivals, from the same rows, and the
  first lines of every board say whom it's about and whose tool it is. A side with no build step
  isn't judged on building: `cig run` had cells there that nothing could close. Output into a pipe
  has a cell of its own. And what's built of one program lies by the program's name: all C#
  programs of a suite had run as the first one built, and no board had a figure from them.
  (Internal.)
- **A function keeps its machine code when it's handed something wrong** (#388, decision 0008,
  section 4). A program that looks through a few thousand rows and catches the errors of the bad
  ones hands null to a function that wants a list. Each time the machine code left, which was
  counted as a guess that failed, and after 64 of them the function was bytecode for the good rows
  too. Now a guess doesn't count as failed where the bytecode raises the error at that very
  instruction and the function doesn't catch it itself.
- **A script whose last line is `app.run()` is as fast the second time as the first** (#388).
  Bytecode that was kept is loaded function by function, and the first call of a function in a
  map's field took the way that only a builtin's call takes: a machine of its own, which reads its
  registers with a check. Everything that was called from there ran there. So such a script took 5
  to 16% more instructions from its second run on, for as long as it had no machine code. That
  first call is one like any other now. A call that does need a machine of its own, as those of
  `files.map(work)` do, gets the faster registers when it turns out to run long.
- **A compiler's answer isn't lost on a busy machine** (#388). When the compiler had ended, cig
  gave its last bytes two seconds by the clock. On a machine that had no processor to give for
  that long the reader hadn't run at all, and `cig cherry warm` said `E2382: it ended and its
  output did not`. The time is counted in steps now.
- **A value that gets too large is an error, and not the end of the process** (#443, decision
  0052). `t = t + t` in a loop, `[t, t].join()`, a `replace` that makes a text longer, or
  printing a list that holds the same one many times (`l = [l, l]`, some forty times) took all
  the memory there was, and then cig aborted with no report, no `ashtray` asked and the journal
  left open. Now whoever makes a text or a list asks first, and says `E514` at the line that
  wanted it. Where nobody has set `CIG_MAX_ALLOC` that's when there is no memory for it, so
  nothing that worked stops working. Where somebody has, it holds for every text and list now,
  and for what a program prints. A message about a value writes only the forty characters that
  it shows.
- **A large compiled program starts sooner** (#388, decision 0051). It read all of its machine
  code at each start: 6.5 MB for the 599 functions of cig-orchestrator, whose `help` runs four
  of them. Now a function's code is read, checked and mapped when the function is first called,
  on Linux. `cig-orchestrator help` takes 0.58 of its cycles, and 22 MB of memory where it took
  46. A program carries a small section more for that, `pieces`, with a hash for each 16 KB of
  its code.
- **A list's head has room for what comes next** (#388, decision 0036, section 2; interface 20).
  It gets a length each for whole numbers, floats and bools that lie in a list by themselves, and
  its state gets bits for that and for data that holds itself. Nobody makes such a list yet, and no
  script does anything else than before. A list can have 4,294,967,295 items at most, which take
  64 GB. (Internal.)
- **A run has its machine code as soon as the compiler has written it** (#388, decision 0015,
  amended). It waited until the compiler had given its memory back and the process that asked
  it was over, too. Now the answer is checked and kept as soon as it's whole, and the run
  takes it there and then: 1.1 milliseconds behind the last byte, and not 3.1. And the
  compiler starts 0.6 milliseconds sooner: the process that asks it no longer reads its line
  with clap, parses the script or looks at the memory twice.
- **Machine code has a function made with no frame** (#388, decision 0048, section 7): it hands
  over what the function captures, and the runtime makes it from that
  (`cig_native::Helpers::new_function`, interface 19). Compiled programs that make many functions
  gain by it. In a build that counts its values (`bench-stats`, which no release has)
  `CIG_LOOKS=always` has the search for rings look at everything it remembers each time.
- **An object goes with its last holder, and its functions with it** (#388, decision 0027,
  section 7). `self.get = pack() => self.n` makes a ring: the object has the function, and the
  function has the object. cig found such rings by searching for them now and then, and with an
  object of two functions that was half of all the work. Now a map knows how many functions
  captured it, so it sees at once when nobody else has it. Making an object with two functions,
  calling both and letting it go takes 0.72 of the time on the VM and 0.60 compiled. An
  object is gone at that moment and not some time later.
- **A function over a list or a map costs less to make** (#388, decision 0027, section 5), like
  the one in `rows.filter(pack(r) => r.id == wanted.id)`. cig wrote down each of them for the
  search. Now a new one has a place of its own, and strikes itself out when it goes. Made,
  handed to one call and gone it takes 0.97 of the time on the VM and 0.98 compiled.
- **An internal error always ends with cig's report.** A panic that came while a value of some
  tens of thousands of levels went took the whole process with it: a segmentation fault, and
  no report. What a deep value leaves to be dropped later was dropped at the thread's end with
  no such place left, one level inside the other, until the stack ended. It stays where it is
  now. No script gets there without a fault of cig's own. **1.26.0 has this.**
- **Machine code stays in a loop over records that were parsed one by one** (#388, decision
  0031, section 2). A map out of `json.parse` gets its shape when a script first names one of
  its fields. Where machine code read that field, it left for each such map. After 64 of them
  the loop went on as bytecode, and from the script's second run on it had no machine code at
  all. Now the map gets its shape there and then. In a script that goes over 500 parsed lines
  again and again, the function that does it runs all of its steps in machine code from the
  second run on, where it ran none. What it printed was right. No release has this.
- **A record that's like another has its shape from the start** (#388, decision 0031, section 1).
  The parser of JSON remembers the keys of the objects it has read. Once a script has read a field
  of one by its name, the next with these keys has its shape when it's made. In a script that
  parses its lines one by one each object had to ask before. It takes 0.87 of the cycles.
- **A merged record stays a record** (#388, decision 0031, section 1). `defaults.merge(options)`
  lost its shape where the options had a key more, and never got one again. So each read of a
  field looked through the keys, and machine code had the runtime do it. It gets its shape now
  like a map from data. A function that takes options over its defaults and reads them in a loop
  takes 0.29 of its cycles with machine code, and 0.88 on the interpreter.
- **A loop that catches errors keeps nothing of the calls they came from** (#388, decision
  0029). Where a script called a function that it was handed, or gave one to `map`, and what
  that called raised an error, the function stayed in memory with all that it had captured,
  one for each error, until the function around the loop ended. A loop of 900 turns had 2,709
  lists, maps and scopes at a time, and needs 12. The same came of a function that machine
  code had guessed wrong about. What the script printed was right. No release has this.
- **What a function had goes soon after it returned** (#388, decision 0037, section 4). On the
  VM its lists and texts stayed until another call used the same registers. So a script that
  read all its data in one function and went on in a loop had both in memory, to its end. Now
  the VM lets go of them at its next sample, within a millisecond or so. Two lists of a million
  texts one after the other take 69 MB at the peak where they took 99.
- **A compiled program can have `map` and `filter` in place** (#388, decision 0047,
  amended). Machine code has the walk over the list, the function and the list that is made,
  and calls no builtin. Where it stops in the middle the function goes on by the bytecode,
  and the builtin makes the calls that are left.
- **A move to another disk that fails no longer destroys the original** (decision 0049). cig
  can't rename across disks, so `fs.mv` copies and removes. When the other disk filled up on
  the way, the script ended with an error, and the rollback took the original away to move
  the half copy back into its place. A file of 3 MB had 1 MB afterwards. The copy is made
  under another name now and takes its place in one step once it's whole and on the disk, and
  only then does the original go. A copy that fails has moved nothing. **Every release up to
  1.26.0 that can move across disks has this.**
- **An `unburn` that was cut short is finished by the next one** (decision 0049). After Ctrl-C,
  a kill or a power cut in the middle, `cig unburn` refused to go on: files that were back
  already counted as changed since the run (E704), a file that had been moved back as gone
  (E703), and cig's own marks as tampering (E760). It took `--force`, and where a run had
  moved one file to the place that another had left, that could take away the one that had
  come home. Now it's enough to say `cig unburn` once more, and `cig runs --verify` names a
  run whose undoing was cut short.
- **`cig unburn` undoes a run that moved a file into a folder and then the folder.** It said
  that the file was "no longer" there (E703) and restored nothing.
- **A run waits for the disk half as often** (#388, decision 0049). One with a single burn had
  the disk confirm something eleven times, and does so six times now. Not a promise is
  another: what a power cut at any point of a run can leave is tried now, state by state
  (`scripts/power-cut.py`, in CI).
- **Removing a folder with many files takes a tenth of the time** (#388, decision 0049).
  `fs.rm` keeps a copy of the folder for `cig unburn`, and had the disk write and confirm its
  files one after the other: 6 seconds for 2,000 small ones. Now it begins with all of them,
  and waits for each behind that: 0.5 seconds. As safe as before.
- **A rollback is on the disk before the journal says so** (decision 0049). For a file named
  without a folder, as `old.txt`, the folder was never confirmed, and for a folder that came
  back none of its files was. A power cut within seconds could leave the change in place, or
  empty files, with a journal that said "restored".
- **A journal has whole lines only, also on a disk that is full.** Half a line stayed behind,
  and what was written next followed it.
- **`cig runs --verify --deep` finds nothing wrong with a run that burned nothing** and whose
  empty journal a power cut took.
- **An error from a disk that is full says so.** The hint behind `E508` looked for the path,
  didn't find what the full disk had cut off, and said that the path doesn't exist.
- **A `for` that writes to another list copies its own no more** (#388, decision 0039,
  amended). A loop that writes to any list had a copy of the one it walks: `for x in xs {
  ys.push(x) }`, or one that calls `push(heap, x)`. Now it looks once, where it begins,
  whether that's the same list, by the registers that it writes through or gives to a
  function that does. Where nobody can tell, it copies as before: a write to a list out of a
  list or a field, a method of a map, a function that is a value.
- **A file and standard input are read straight into their text** (#388, decision 0045,
  amended). `fs.read_text`, `fs.read_lines` and `stdin()` had the library read into a buffer
  of its own, and copied that into a text. Now the system writes to where the text stays.
  `stdin()` of 6.6 MB takes 0.73 of the cycles it took, those of the system among them, and
  `stdin().lines()` 0.72. A filter that prints one of ten of 100,000 lines takes 19.8 ms
  from its start to its end, where it took 24.3. Lines are found 32 bytes at a time.
- **What turns warm late in a script's first run is compiled for the second** (#388, decision
  0015, amended). A run asks for native code while it runs. What it found after its last
  question waited until two runs agreed, and a script with many short functions got the rest
  of its code after up to nine runs. Now the run asks once more at its end. Nobody waits for
  that, and a script that was cut short asks nothing. `cig run --explain-tiers` says so
  (`asked-again`).
- **A script's first run asks for machine code sooner** (#388, decision 0015, amended): after
  225,000 steps of its bytecode, some three milliseconds, where it was 590,000. It knows more
  by then, too, since its first samples lie eight times as close together. Whole first runs of
  37 programs take 0.96 of the time, `spectral` 0.75 and the longer ones of five everyday
  scripts 0.85 to 0.97. One that ends just after it asked takes up to 18% longer, once.
  Where the compiler finds nothing worth its while yet, the run asks again when it has done
  twice as much as when it asked, and not as when it was answered.
- **cig's check of its machine code isn't fooled by a sort** (#388, decision 0012, amended). A
  run times a few thousand steps without its machine code now and then. It held the middle of
  that to what all of its steps had taken, every sort and every search in them. So a script
  with much of its time in builtins looked quicker on its bytecode than it is, and had whole
  runs there. Now the same number of steps with machine code is timed right in front. Of 640
  runs of ten everyday scripts 20 were on the bytecode to compare, where it was 44.
- **A key is found with one look** (#388, decision 0044, amended). A map of more than a few keys
  hashed the key, went to its table's walk, and compared the key by its length, its last byte
  and its two halves. A key of 4 to 16 bytes is read once now, as two words, which are hashed
  and compared. And the first bucket is looked at before anything is called: it says of most
  keys where they are, or that they're nowhere. In compiled programs `counts.inc(word)` takes
  0.81 of the cycles, a read 0.91, and one of a key that isn't there 0.89.
- **A sort key, and what `map` and the like are given, become machine code in `cig run`** (#388,
  decision 0004, amended). `people.sort_by(pack(p) => [p.city, p.name])` calls a function that
  counts no step, so cig never found out that it's hot. Now a builtin's calls count. A script
  that sorts records takes 0.92 of the time from its third run on.
- **So does a loop that only calls what is hot** (#388, decision 0004, amended). `for i in
  0..20000 { advance(0.01) }` stayed bytecode, and each turn went into machine code from there,
  for some 850 instructions. Now cig counts that, and the next build has the loop. `nbody` of
  the compute programs takes 0.75 of the time, and is no slower than compiled.
- **In how many loops a frame is, its place in the code says** (#388, decision 0018,
  amended). Machine code wrote that down at each loop and before each call, and only an error
  that ends a script's steps asked for it. Now a function with a loop can be in place of its
  call in machine code: its frame is made from the bytecode alone, as any other's. So can one
  with a `try`, since an error finds that by where it was raised (decision 0038).
- **No run is slow only to find out what is faster** (#388, decisions 0012 and 0017, amended).
  cig times a script's runs to know whether its native code pays. A script whose first run
  lasts gets that code while it runs, and then there was no run on the bytecode to compare
  with. So one of the next ones was all on the bytecode: twice as long as the others or
  longer in 16 of 47 programs, and 33 times in Queens of Are We Fast Yet. Now each of the
  timed runs has its native code off now and then, for a fiftieth of its time at the most,
  and that says it. Whole runs are compared only where the bytecode takes no more than a
  sixth longer. `cig run --explain-tiers --json` says what the runs were held to (`held_to`).
- **A builtin makes its calls of a function in one go** (#388, decision 0047). `xs.map(f)`,
  `filter`, `each`, `any`, `all`, `find`, `reduce` and `sort_by` had the VM set up for each
  call of `f`, and once more for each item. Now that's done once for all of them. An item
  costs 25 to 43 cycles for a short function, where it was 95 to 114, and in a compiled
  program 26 to 41 instead of 130 to 270. Ten items through `x + 1` take 0.44 of the time,
  and compiled 0.41. Of ten everyday programs `sort` takes 0.66 of the cycles, and all of
  them 0.93 in the mean. What the function sees of the list, errors, `E506` and the step
  budget are what they were.
- **`json.stringify` writes records in half of the time** (#388, decision 0035, amended).
  Most JSON is records with the same keys, one after another. cig put each key in quotes
  anew. Now it keeps the keys of a kind of record as they're written, from its second record
  on, and it holds nothing while it walks the first 32 levels of a value. The plain values of
  a record are written by one small loop, each together with its key. A document of 300
  people takes 33 microseconds where it took 66. Not a byte of any output is another.
- **Most floats become a text much sooner** (#388, decision 0035, section 10). A float with
  up to three digits behind the point, like `12.99` or `250000.0`, is a whole number of
  thousandths, and its digits are written straight from that. `str(x)`, `"${x} EUR"` and JSON
  all go that way. A price in a text takes 0.78 of the cycles. The text is the one it always
  was: checked for more than 160 million floats.
- **A loop that hands a function to `map` gets better while it runs** (#388, decision 0017,
  amended). A run that lasts tries whether its native code is faster than its bytecode, and
  takes a better build when there is one. In a loop that has `map`, `filter`, `sort` or
  another builtin call a function in every turn it never came to either, however long it
  went on. Now it does, as any other loop.
- **A pattern is compiled for the texts it meets** (#388, decision 0045, amended). In a
  pattern, `\w` is any letter of the world. To compile one for all of them took up to a
  millisecond, nearly as long as cig takes to start, and so for each pattern of a script.
  Most texts are ASCII, and for those a pattern has a form of its own now, which takes ten
  microseconds. A script that asks ten patterns once each takes 0.35 of the cycles from its
  start to its end, and one with a single pattern 0.61.
- **`range` at the ends of the ints** (#388). `range(-9223372036854775807, 9223372036854775807)`
  is an error now (E512, more than 10,000,000 numbers), and `range(9223372036854775806,
  9223372036854775807, 2)` has one number. Both went on without an end in every release and
  took memory until the process was ended: the first one's size was reckoned in ints that
  don't hold it, and the second one looked for the number behind the last.
- **Machine code calls most builtins without a frame** (#388, decision 0048). 109 of the 178
  builtins and methods are given their arguments and nothing else, and their type says so now.
  A body calls one with up to three values in the machine's registers, and an error gets its
  line when the VM has the frame. A text in quotes with up to three parts that aren't
  constants is put together the same way, and one that grows, `page += "<${x}>"`, gets its
  parts straight behind it. And a body asks once where the value under a
  key of a map lies, for `m[k]`, `m[k] = v`, `m.has(k)`, `m.get(k)` and `m.inc(k)`.
  It gives a list room for an item, and the body puts the item there.
  Nothing in cig asks for any of this yet; the next CigCompile does.
  `cig-native`'s interface is 18, so machine code that was made for an older one is made
  again.
- **`json.stringify` writes texts by the word** (#388). Each key and each text was looked
  at byte by byte for what JSON writes another way, and copied by a call. Now that goes
  eight bytes at a time, and a short one is written where it belongs in two moves. Long
  texts take 0.69 of the cycles, a list of short words 0.89, a list of records 0.92.
  Not a byte of any output is another.
- **`join` writes a text once** (#388). It was put together in a buffer that grew as it
  went, and copied from there. Now the parts say how long they are, and each is written
  where it stays. Only a list with a float, a list or a map in it goes by way of the
  buffer. Joining forty numbers takes 0.79 of the cycles, and five texts 0.93.
- **A method of a large map costs one lookup less** (#388). `counts.inc(word)`, `m.has(k)`
  and `m.get(k, 0)` looked for a function of the map's own under the method's name first,
  at each call. A map of more than 32 keys knows now whether it was ever given such a key.
  Those three take 0.86 to 0.90 of the instructions.
- **Machine code asks where a shared variable lies** (#388, decision 0018). A variable
  that a function shares with one made inside it lives in a cell, and the VM had to read
  and write it for machine code each time. Now the runtime says once where its value is
  (`captured`, as for what a closure captured), and such a function may have the calls it
  makes in place. Nothing in cig asks for it yet; the next cig-compile does.
  `cig-native`'s interface is 17, so machine code that was made for an older one is made
  again.
- **A long list is sorted in a quarter of the time** (#388, decision 0046). `sort` and `sort_by`
  compared two whole values some thirteen times for each item of a list of ten thousand.
  Now each key is made into a number that goes where the key goes: a number's own value, a
  text's first eleven bytes. The numbers are sorted, and the values are asked only where
  two numbers are equal and don't say it all. That goes for keys of one kind and for lists
  of such parts: `people.sort_by(pack(p) => [p.city, -p.age])` sorts by city, and then the
  people of each city by age. The order is what it was. Ten thousand numbers or names take
  0.23 to 0.24 of the cycles, as many records sorted by two keys 0.40, ten numbers 0.63 to
  0.69, and lists of two or three items what they took.
- **A `snuff` that a `finally` drops leaves the first one alone** (#388). Here the `break`
  drops the second `snuff`, and the function gives `n`:

  ```
  pull f(n) {
    try { snuff n } finally {
      for i in 0..2 { try { snuff 100 } finally { break } }
    }
  }
  ```

  1.26.0 gave 100, without a word, and so did 1.25.0 with `--engine vm`. It took a `finally`
  with a `snuff` in it that didn't count in the end, since a `break`, a `continue` or an error
  that was caught in there came after it. Both values waited in the same place. The
  tree-walker was always right.
- **A pattern is found in a fiftieth of the time, and text functions copy only what they
  change** (#388, decision 0045). `text.matches` and the others compiled a pattern once and
  then copied it for each call, which took two microseconds. It's lent now, and a search in
  a short text takes 43 nanoseconds. `replace`, `lower`, `upper` and the `trim`s give back
  the text itself where nothing in it changes, and `split`, `replace`, `find` and `count`
  look for one character thirty-two bytes at a time. A `replace` that finds nothing takes a
  quarter of the time and one that does half, a script that makes a page from a template
  0.70, and one that counts words 0.59. A script that makes its patterns while it runs no
  longer keeps all of them: there are 256 at the most.
- **`replace` writes its text once, and small numbers have their texts ready** (#388, decision
  0045, amended). A `replace` that finds something wrote its text into a buffer and copied it
  from there. Now the places it found say how long the text gets, and it's written where it
  stays: 0.79 of the cycles for a word with one such character. `text.contains` looks
  the way `find` does and takes 0.46 in a text of 500 characters. `str(n)` from 0 to 255
  gives the thread's own text for that number, in 0.40.
- **An object from data has room for the key that a script adds** (#388, decision 0031,
  amended). `person.visits = 0` for each of the people that `json.parse` read moved all of a
  person's values to a block of their own. Now the shape remembers that, and the objects of
  the next text have the room from the start. A script that reads 300 people, adds a key to
  each and writes them takes 0.98 of the cycles. Reading 200,000 objects and adding a key to
  each takes 66 MB at the peak where it took 89.
- **`json.parse` reads objects quicker** (#388, decision 0035, amended). The loop over an
  object's plain values shared its registers with the whole reader, so the place in the text
  went to memory and back at each value. It's a function by itself now. A document of 300
  people is read in 0.94 of the cycles, and a script that reads, changes and writes one
  takes 0.96.
- **A new field goes straight behind the last one** (#388, decision 0032, section 3).
  Where an instruction writes `o.x`, its cell keeps the shape that a map has with the field
  and now the one that it had before, too. So a map that lacks the field gets it by one
  compare. The interpreter takes 0.88 of the cycles for an object of eight fields, and
  machine code needs no request to the runtime for it. A place that several kinds of objects
  come to by turns knows them all.
- **A float becomes a text in half of the time** (#388, decision 0045, amended). `str(x)`,
  `"${x}"` and `exhale x` of a float went through the standard library's formatting. Now they
  take the algorithm that `json.stringify` has used all along. Where the two would write
  something else the old one still does it: a float with an exponent, and one that lies in the
  middle between two texts of the same length. So a script prints what it printed.
- **A word is found in a large map in two thirds of the time** (#388, decision 0044). Nearly
  half of a lookup was the library's SipHash. A key's hash is two multiplications now, with a
  secret that each thread draws at random, so that nobody can choose keys that pile up. If
  keys pile up all the same, the map notices and goes over to SipHash.
- **On a busy machine a script's first run gets its machine code, too** (#388, decision
  0015). The compiler that a running script asks gave way to everything else. Where every
  processor has something to compute, as on a build server, it never got its turn, and the
  script stayed on its bytecode. It has an ordinary priority now until the run is over, and
  the lowest from then on. First runs of seven programs on four processors, with four others
  computing there, take 0.71 of the time in the mean, and two that go on for a second 0.22
  and 0.41. It isn't build servers alone: on a desktop with a browser open, 19 of 90 starts
  of three programs ran 1.7 to 12 times slower than the others, and now none of 90 does.
- **A list that loses its first item moves nothing** (#388, decision 0043). `xs.remove(0)`
  moved all the others by one place, so a queue took time by the square of its length. Now
  the list begins one further on, and `xs.insert(0, x)` puts a value in front the same way.
  Emptying a list of 80,000 from the front took 1.1 seconds and takes 3 milliseconds,
  building one from the front 1.1 seconds and takes 5 milliseconds, and a queue that grows
  to 80,000 took 1.1 seconds and takes 7 milliseconds. Taking one out in the middle moves
  those on the shorter side of it. A list of up to 32 items is moved as before.
- **Machine code begins a loop over a map or a text without a frame** (#388). For each
  loop that it begins over anything but a list which nobody writes to in it, a call's
  frame was stood up and taken down again. The runtime does it where the body stands now,
  as it does a builtin's call.
- **Six more things that took time by the square of their length don't any more** (#388).
  They were found by asking of each thing that a script does all day how long it takes for
  four times as much.
  - `a = a + [x]` and `a += [x]` copied the whole list each time. If nobody else holds the
    list, it's made longer where it lies (decision 0033): 80,000 times took 3.5 seconds and
    takes 0.004.
  - `m.out = m.out + x`, `xs[i] = xs[i] + x`, and `out = out + x` in a function that shares
    `out` copied the text or the list each time as well. It's made longer in its place now
    (decision 0033): two characters 80,000 times took 124 ms and take 6, and an
    item put behind a list 32,000 times 530 and 3.
  - `t = "${t}${x}"` with a float, a list or a map as `x` wrote all of the text anew, since
    such a part says only when it's written how long it is. Now that part alone is written
    first (decision 0033): a float behind a text 80,000 times took 7.1 seconds and takes
    0.02.
  - `xs.unique()` compared each item with all that it had kept. It asks by a hash from the
    seventeenth kept item on, and says the same: 16,000 records took 1.7 seconds and take
    0.002. A long list that's in there a thousand times is read once.
  - `t[i]`, `t.len()` and `t.slice(i, j)` walked a text that isn't one byte a character from
    an end, each time, and one `é` is enough for that. A long text that's asked again
    remembers where its characters lie (decision 0040): reading 40,000 of them one after
    another took 46 ms and takes 1.3, and 40,000 slices of five took a second and take
    0.002.
  - `xs.remove(0)` still moves the other items down by one place, and does it twenty times
    faster in the releases for Linux on x86-64. They have a `memmove` of their own, which
    used the processor's string instruction for it. That one goes byte by byte where a block
    moves by less than 64 bytes. To empty a list of 20,000 items from the front took a
    second and takes 0.055.
- **A `for` copies its list only where somebody may write to one** (#388, decision 0039).
  A loop sees each item as it was when the loop began, so it walked a copy: a block, and a
  holder more for every item. Where nothing in the loop writes to a list, nor any function
  that it calls by name, it walks the list itself now. None of the 124 programs that cig is
  measured with ever needed the copy. Compiled, Bounce of Are We Fast Yet takes 0.65 of the
  cycles it took, `nbody` 0.86, and walks of a few items 0.76 to 0.95. Interpreted, programs
  that walk lists take 0.96 in the mean.
- **A text that grows in a loop is no longer copied each time** (#388, decision 0033).
  `t = t + x`, `t += x` and `t = "${t}..."` made a new text with the old one in it, so
  building one took time by the square of its length. If nobody else holds the text, it's
  made longer where it lies now. A script that appends two characters 200,000 times took
  855 ms and takes 9, and one that puts a number and a comma behind the rest as often took
  11.6 seconds and takes 0.01.
- **A text that's put together from parts is written once** (#388, decision 0033).
  `"item-${i}"` went into a buffer and was copied from there into its own memory. Texts,
  whole numbers, `true`, `false` and `null` say how long they are, so the text is made
  that long at once, and each part is written where it stays. A float in a text is no
  string of its own first. And a text made of parts that are known to be one byte a
  character knows that too, so `len` and `s[i]` needn't read it. And in `"${a}:${b}"` a
  part whose kind isn't known is no text of its own first, unless what stands behind it
  could change it. Sixteen programs that do little else take 0.87 of the cycles in the
  mean: `"${a} ${b} ${c}"` in a function 0.70, a float in a text 0.88, `"item-${i}"` 0.98.
- **A loop that raises in each turn goes on as bytecode** (#388, decision 0008, amended).
  An error that ends machine code and is caught beside it costs the way out and a way in
  again. After 64 of them in a loop that does little else, the loop is the bytecode's.
  Only an error that machine code raised by one of its ways counted for that. Now each
  does: whoever raised it, and out of a function that machine code called too. And a
  function whose machine code was given up altogether runs as one that never had any. It
  went on in the loop that stops where machine code can be entered, which took 7 to 11%
  more instructions in such a loop.
- **Machine code opens and closes no `try`** (#388, decision 0038). It asked the VM for
  both ends of each one. An error that leaves machine code says where it was raised, and
  by that the VM finds the `try` that takes it. `cig-native`'s interface is 16, so machine
  code that was made for an older one is made again.
- **A body is called with values, not with registers** (#388, decision 0041). Machine
  code hands a function its first four arguments in registers of the machine's and
  lends them, and gets the result in one. The VM calls bodies in the same way.
  `cig-native`'s interface is 16, so machine code that was made for an older one is made
  again.
- **What programs run lies together in cig's file, too** (#388, decision 0014). What a
  start runs was put side by side before. What a script comes to that runs on, the second
  tier and what it counts, lay in 30 more places, and a system maps 64 KB around each. A
  release runs the programs of `bench/compute` while it's linked now, and puts what they
  come to behind that. At their peak everyday scripts of the repository hold 4.6 MB where
  they held 5.7, and programs that make things 3.8 for 4.7. They take the cycles they took.
- **A run outlives its compiler** (#388, decision 0015). A run asks a compiler for machine
  code while it goes on, and that one takes as much memory as a small script, or more. In a
  container with little memory the kernel ended one of the two, which could be the script:
  one that ran in 16 MB with no compiler there was ended in 32 with one. The compiler is the
  first to go now, and the script goes on by its bytecode. With less than 256 MB left it
  makes one function at a time, and with less than 16 it isn't asked. Where a container ends
  all of its processes together, as Kubernetes has it, 128 MB have to be left.
- **A `try` costs nothing until something is raised** (#388, decision 0038). Each
  `try` made a record of where it is and took it away again, though hardly one ever
  sees an error. Now the VM finds the one that takes an error by where that was
  raised, in a table that a function gets when it's loaded. This comes on top of what
  an entry below says of a `try`: a loop with one in each turn takes 0.35 to 0.49 of
  the cycles it took after that, a call of a function with one 0.69, a script that
  turns texts into numbers 0.63, and a loop that catches an error in each turn 0.89 to
  0.93. A `try` with a burn inside keeps its record, and so does every other one of its
  function.
- **Machine code calls a function that has a `try`** (#388, decision 0038, amended). Such a
  function was the VM's to call, so a loop that calls one hardly ever got machine code. An
  error in it is found by where it was raised, so there is nothing to make for the call now.
  It takes a compiler that knows of it, the next cig-compile.
- **A `finally` costs nothing beside what it does** (#388, decision 0038, amended). One kept
  records for every `try` of its function, since it goes on behind whoever came into it. The
  lowering writes it out now: once for the end of the `try`, for the end of its `ashtray`,
  and for each `snuff`, `break` and `continue` that leaves it, and once for errors. So what
  comes next is always known, and only an error that waits in one is recorded. On the
  interpreter a call of a function with a `finally` takes 0.52 of the cycles it took, a loop
  with one in each turn 0.18, and an error that goes through one 0.91. Machine code has such
  functions from the next cig-compile on: 0.05, 0.02 and, where every turn raises, 1.09.
  One stays in one place, with records as before, where its copies would have more than 256
  statements and expressions together, where a function is written in it, or where a burn is
  around it or inside.
- **A `cig` that was put into another folder finds its compiler again** (#388, decision 0009,
  amended). A home remembers where the compiler lay that it trusts. If that file was gone,
  every run said "no compiler is there" from then on and stayed with the bytecode, though the
  new folder had one beside `cig`. Now cig's own places are looked in then, as in a home that
  never had a compiler.
- **On one processor a script's first run gets its machine code, too** (#388, decision
  0015). The compiler that a run asks gives way to everything else. In a container with
  one processor, or on a small virtual machine, that meant: until the run was over. It
  shares the processor now, and gives way once the run has ended. First runs of 0.24 to
  0.55 s take 0.16 to 0.27 of that. Since the run pays for the compile there, it asks when
  it has taken about as long as that will. So 22 shorter scripts take what they took in
  the mean, and one that ends just then a third longer. A script that sleeps, as a game
  does between two frames, keeps the processor for its frames as before.
- **A script's first run has more machine code, and sooner** (#388, decision 0015).
  With a processor to spare a run asks for it after 7 ms however long the script is; one
  of 54 kB waited for 83. When it has its answer it asks for what turned hot meanwhile,
  where it waited until it had run as much bytecode again, which often was never. And
  `cig` tells the compiler how many processors are free (`--threads`), since that one
  opens no file and can't see it, and it makes as many functions at a time. The next
  CigCompile takes that. With it, whole first runs of the twelve programs of Are We Fast
  Yet take 0.92 of the time in the mean, CD 0.69, List 0.76 and the others 0.93 to 1.03.
  Scripts that are over within 50 ms take what they took. The first question a home ever
  asks takes ten milliseconds less.
- **A list is sorted by its items** (#388). `sort`, `sort_by`, `min` and `max`
  put lists and maps in order by the way they print. So `[[10], [9]].sort()` left
  10 in front of 9, and a key of two parts, `sort_by(pack(p) => [p.city, -p.age])`,
  gave a wrong order and said nothing. Lists go item by item now and maps entry by
  entry. Nothing is printed for that any more: 20,000 keys of three parts are sorted
  in 10 ms and not in 44. A NaN goes behind every other number. Before, a list with
  NaNs in it came out in no order at all, and from 21 items on cig could crash on it
  (`E901`). The language's page says what the order is.
- **What a script says goes out in blocks** (#388, decision 0042). Each `exhale` was a
  system call of its own. A script that says a lot, and not to a terminal, has its lines
  gathered now: 200,000 of them into a pipe took 136 ms and take 41, into a file 132 and
  42. Other languages do that and lose something by it, and cig doesn't. The lines are
  written before anything else that the script does where somebody could see it: a file, a
  child process, a line on standard error, a question. None waits longer than 5 ms, so a
  script that's killed has said what it said. A full disk is an error of the script as
  before, also for the last line.
- **Two texts are compared eight bytes at a time in every release for Linux** (#388).
  These releases are linked with musl, whose `memcmp` looks at one byte at a time, and
  every `==` and `<` of two texts, every sort of names and many a look into a map went
  through it. `cig-copy` has one that reads eight at once now. `==` and `<` on names of
  47 characters take 0.40 of the cycles they took, sorting 4,000 names 0.51, and
  programs of short texts what they took.
- **A list and a map are one block** (#388, decision 0036). Each was two: a counted
  cell of Rust's library, and a vector's memory with the values. Now cig has a
  counted pointer of its own, and up to 32 values lie behind the head. So what a
  script makes is taken from the allocator once and given back once. In the interpreter
  programs that make things take 0.92 of the cycles they took, the twelve of Are We Fast
  Yet 0.94. Machine code gains more: the word that has a map's shape says by a bit
  whether the values lie in its block, so whoever knows the shape asks nothing more.
  Compiled by a CigCompile that goes by that, seven of the twelve take 0.87. One item
  pushed to a list is no call any more. Native code that was made for an earlier build
  is made again (`cig-native`'s interface is 16).
- **Machine code finds a character by itself, and makes a list longer where it lies**
  (#388). Its context says where the texts of one character are (`letters`), and the
  runtime repeats the list of `[null].repeat(n)` in place (`repeated`). Nothing in cig
  asks for these yet; the next CigCompile does. `cig-native`'s interface is 15, so
  machine code that was made for an older one is made again.
- **Machine code asks what two values are to each other with no frame** (#388):
  whether two lists or maps are equal, and which of two texts comes first
  (`compares`). It belongs to interface 15 as well.
- **Nothing is left above machine code** (#388, decision 0037). A function that
  returned left in its registers what they had, and whoever was called there next
  let go of it. Machine code asked all of its registers for that at each call. Now
  the one that returns lets go, and the VM does before machine code goes on behind
  it. It belongs to interface 15 as well.
- **cig reads JSON by itself** (#388, decision 0035). `json.parse`, `json.load`
  and `proc.json` went through a library that calls a function of cig's for each
  value it finds. Now one pass over the text makes the values where they stay,
  and an object is held against how the one before it was written: its commas,
  keys and blanks are read by one compare. Reading takes 0.55 of the cycles over
  six kinds of texts, a log that is parsed line by line 0.51, and numbers with
  powers, with twenty digits and small ones 0.71. Values, their order and the
  words for a mistake are the same.
- **An indented JSON text ends its indentation at level 64.** `json.save` and
  `json.stringify(value, true)` write two blanks a level on each line, so a text
  took room by the square of its depth: 20 KB of `[` loaded and saved were 200
  MB. What lies deeper than level 64 is indented like level 64 now. The value is
  the same.
- **JSON may nest as deep as it likes.** `json.parse` and `json.load` stopped at
  128 levels with "recursion limit exceeded", and could not read back what
  `json.stringify` had written. They read any depth now, and a mistake far down
  in a text is named where it is.
- **A `try` costs two thirds, and so does a caught error** (#388). Each `try`
  took a record with room for a whole error and copied it on the way in and out, and
  the VM left its fast loop for both. An error stays in its box now, the loop goes on
  behind the `try`, and the map that a script gets of an error has the shape of the
  one before. A loop with a `try` in each turn takes 0.64 of the cycles it took where
  nothing is raised, and 0.63 to 0.75 where each turn catches an error. A script that
  turns texts into numbers, of which one in fifty isn't one, takes 0.79.
- **A closure that is gone in a moment costs next to nothing to look after** (#388,
  #408, decision 0027). cig looks now and then for functions that nothing but
  themselves hold. How often went by how much each new closure was over, though most
  are gone in the next moment. What a closure holds counts now when it is still there
  after a while, and a glance says of most that a call has them still. A script that
  hands closures over a record to a call takes 0.90 of the cycles it took, and Havlak
  of Are We Fast Yet 0.93. Objects whose methods hold them take 0.77 where they come
  and go, and are let go of as soon as before.
- **Machine code can fill a new list or map by itself** (#388). The runtime gives
  it an empty one with room for its values (`new_map`, `new_list`), and takes a
  holder from each of several values at once (`let_go`). Nothing in cig asks for
  these yet; the next CigCompile does. `cig-native`'s interface is 14, so machine
  code that was made for an older one is made again.
- **A run can be undone however deep the state of its burns nests.** `burn (s) { }
  unburn { }` keeps its state map in the journal, and the journal's reader takes 128
  levels. A state that nested deeper (a list of lists, a chain of 125 maps) made a
  line that nobody could read: the run ended `ok`, and `cig unburn` undid nothing of
  it, its files included. Such a state is kept as flat rows now. So is one that holds
  the same parts in many places, which could end cig after the burn had run. A run
  that an older cig recorded with up to 1,000 levels can be undone too.
- **A run that crashed while it wrote to its journal can be undone in two goes.** The
  first undo wrote its marks behind what was left of the last line, and nobody could
  read the journal after that. Journals that were left so are read again.
- **`pass.memo` gives a deep result back.** From 127 levels on it was `null`, with a
  pass that verified. A result that holds itself is an error, and no longer ends cig.
- **`json.parse` reads every float as it is written.** One in seven came back as its
  neighbor: `json.parse("1695770.9289878113")` was 1695770.928987811, and
  `json.parse(json.stringify(x)) == x` could be false. `float("…")` was always right.
- **`==` takes as long as the two values are large.** It took time by the square of
  the depth (32,000 lists in one another: a second), and twice as long with each
  level where a value holds one part in two places: 40 such levels would have taken
  more than a day. It needs no more of the stack for a deep value either.
- **What a start runs lies together in cig's file** (#388, decision 0014). It
  was 670 KB in 48 places of 11 MB, and the system brings in 64 KB or more
  around each. A release for Linux is linked twice now: once to see what a
  start runs, and once with that in front. A script of one line takes 15% fewer
  cycles in cig and 17% fewer in the kernel, and holds 2.4 MB at its peak where
  it held 5.1. A compiled program starts from the same file, and gains the same.
- **The addresses in cig's data move from a packed table** (#388, decision
  0026). cig is loaded at another address each time, and 13,600 pointers in its
  data have to follow. The table that says where they are is 4 KB on x86-64
  Linux, where it was 325 KB that each start read in. A start takes 4% fewer
  cycles and holds 0.3 MB less, and the file is 0.3 MB smaller.
- **The heap begins with 32 MB, not with a gigabyte** (#388). A start writes to
  45 pages of what mimalloc keeps of an arena of 1 GB, and to 6 for its
  smallest. A program that needs more gets the gigabyte then. Of the first
  arena 4 MB are in small pages, where 8 were: a start needs 2.2, and programs
  of some megabytes (`json`, `words`, `maps`) take 5 to 8% fewer cycles.
- **A start makes no thread on Linux** (#388). The interpreter had one, for its
  256 MB of stack, and the main thread waited for it. In cig's static builds the
  main thread moves to such a stack itself. That is some 10% of a start's cycles
  and 25 of its page faults. cig also starts with 320 MB of address space, where
  it needed 440 and crashed again with 1.1 to 1.35 GB.
- **A start looks for less** (#388): the settings are read three times and not
  five, and a run's new folder isn't searched for a pin.
- **A record keeps its values alone** (#388, decision 0034). Each map had its keys
  beside its values, though its shape says which keys it has. Making an object
  counted every key, and so did copying and dropping it. Now the keys are the
  shape's. Programs that make objects take 0.92 of the cycles they took, and ones
  that read and write maps of more than 32 keys 0.85. Native code that was made for
  an earlier build is made again.
- **A value that is shown twice is shown as it was each time.** In
  `exhale l, l.pop(), l, len(l)`, and the same way inside a string, the first `l`
  was shown as it was *after* `pop`, where `l` is a `stick`. `cig run` did that;
  `--engine tree` didn't.
- **`m.inc("me")` where the map holds itself is an error like any other.** It ended
  cig (E901), since the message shows the entry while the map was being written.
- **A map's own `len` behind 65,536 other keys isn't a text's.** Where one place in
  a script called `x.len()` on such a map and then on a text, `cig run` could call
  another of the text's methods. `--engine tree` didn't.
- **A field that's added costs what one that's changed does** (#388, decision
  0032). `o.x = 1` on a map that had no `x` yet left the fast path, and the
  map's keys were looked through. Machine code had to hand the instruction to
  the interpreter each time. Now the place in the script knows which kind of map
  comes of which. An object that gets three fields takes 0.50 of the cycles
  it took, one that gets eight 0.31. Native code that was made for an earlier
  build is made again.
- **Objects and closures take fewer cycles to make** (#388,
  decision 0033). Their parts were put together on the stack first and copied
  from there, and the processor had to wait for each copy. An object of eight
  fields takes 0.78 of the cycles, a function that captured a variable 0.88.
- **`json.stringify` and `json.save` write the text from the values** (#388,
  decision 0033). They made a copy of the whole value first, with every key
  hashed. The text is the same to the byte, in 0.31 of the cycles for a list
  of records. A value may be nested as deep as memory goes. One of 400,000
  levels ended the process before.
- **Fields of parsed data are read like any other** (#388, decision 0031).
  `row.price` of a map from `json.parse` or `csv.parse` looked through the
  map's keys each time, and machine code had to ask the runtime. Now such a map
  is a record like one the script writes. A loop over parsed rows takes 7 to
  17% fewer cycles as bytecode, and up to half with machine code. What a
  script reads can't use up memory that way: data makes at most 4,096 kinds
  of record in a run.
- **A function kept by nothing but itself goes with the call that made it**
  (#408, decision 0027). A function holds the names it was made beside, and
  its own name is one of them. So a function declared inside another was never
  let go of, and each call left its scope behind until the run ended: 480 bytes
  on the tree-walker, and 170 on the VM where the function calls itself. A
  script that ran for days grew for days. When a call, a block or a turn of a
  loop ends now, cig sees whether anything else still leads to what it leaves.
  That covers functions that call each other, an object whose methods read it,
  and a function that was handed out and dropped later. What a script prints
  is the same. In an embedding, an interpreter that is dropped takes its
  script's functions with it.
- **A method you write is a call like any other** (#388, decision 0030).
  `o.f(x)`, where `o` is a map with a function in `f`, began a new run of the VM
  for each call. Now it gets a frame on the run it is in. A recursion through
  methods needs no deeper stack than any other, and programs written with
  objects take a tenth fewer cycles.
- **The VM calls machine code the way machine code does** (#388, decision 0030):
  with no frame, and one word left behind. Bytecode that calls a compiled
  function saves some 1,000 machine instructions a call and return.
- **`math.clamp` with a bound that is not a number is an error.** It crashed cig
  (E901).
- **Native code calls by itself** (#388, decision 0029). A call from one
  function's machine code to another's went through the runtime and cost more
  than the same call on the bytecode. Now machine code enters the other
  function's code directly, by index or through a function value, and leaves
  one word behind from which cig makes the call's frame if it ever has to look.
  A function that takes only numbers is called with the numbers alone.
  - **Bytecode beside machine code runs on the VM's fast loop.** Each call that
    the VM made in a function with machine code cost 390 instructions more than
    in one without.
  - `cig-native`'s interface is 11: a record of each call, a row for each
    function of a program, slots for a typed entry's arguments, and the layout
    of a function's block and a text's.
  - Nothing changes for a run without machine code.
- **Native code may read lists, maps and counts where they lie** (#388,
  decision 0028). `cig-native` states how a list's and a map's block is laid
  out, and cig checks its own against that before it loads any native code.
  Nothing changes in this build of cig but the interface: a
  program built by an older `cigcompile` carries its own runtime, and code
  that an older `cig-cherry` made is made again.
- **`time.mono_ns()`: nanoseconds, on a clock that only goes forward** (#388).
  For how long something takes. `time.now_ms` is the time of day in whole
  milliseconds: too coarse for anything short, and set back whenever somebody
  sets the clock. It counts from the first time a run asks, so the first answer
  is 0 or near it. Inside a pass it is a clock like the others, and needs
  `until`.
- **The field: every language cig is held against, from one command** (#388,
  S1). `bench/field/field.py` fetches what runs thirteen languages at pinned
  versions, holds each release to its sha256 and its project's signature,
  installs them as a normal user, starts them in 39 documented ways, and puts
  them on one board with `cig run`, compiled CigScript and compiled
  CigarScript. The board is made by one script and made again by another that
  shares no code with it.
  - **The programs** are Are We Fast Yet's, the same code in every language:
    ported by hand to CigScript, CigarScript, Go, Zig, PHP, Julia and Rust,
    and the suite's own in C++, C#, Java, JavaScript, Lua, Python and Ruby.
    Each prints one line, and a side that doesn't isn't measured. Two of the
    fourteen have no license at their source and aren't here.
  - **`SPEC.md`** defines every number, and `holdout.toml` draws the programs on
    which nothing is tuned. The first four drawn have been worked on since:
    they are marked as spent, and every board says that it has no hold-out set
    until new programs are in.
  - **A verdict has to be proven.** `ahead`, `behind` and `level` are read off
    one exact interval of the ratio, with the same margin of 1% both ways. What
    isn't proven is `not decided` and stays open.
  - **Every program gets what it would get from its user:** all of the machine's
    fast cores, with every process it starts counted, its compilers and
    collectors among them. A build holds one program on every side, and is timed
    from nothing and after an edit.
  - **The others run at their best:** each side has a mode with everything its
    own documents name for speed. C# and Java aren't part of CigarScript's bar,
    and every loss to them is published beside it.
  - **A board shows its own noise:** one side of each tier is measured twice, and
    each row has the processor's name, its clock and its heat.
  - **It says what one would get:** each of cig's sides also stands beside every
    single side of its tiers, all dimensions in one line, and the board prints
    the build, the command and the environment of every side.
  - **The same memory for everybody:** `field.py limits` gives each side as many
    megabytes as the others, as a container does, and `limits.py` makes a page of who
    still runs and how fast. It's shown and not judged.
  - **A session looks first:** after three passes over everybody only the sides
    that could still be the best of their tier go on, so a program's session
    fits in one job of GitHub's runners.
  - CI runs the harness's own tests, and the CigScript programs on both
    engines.
- **The Linux releases for ARM are loaded at another address each time,** as
  every other release of cig is (#339, decision 0026). Rust links a static
  program so for x86-64 alone, and cig's `linux-aarch64` and `linux-arm` lay
  at a fixed address, which makes a program easier to attack. A program that
  `cigcompile` builds for these machines carries that cig, and is loaded at
  another address too. The release checks each Linux build for it.
- **A bug report that is deleted stays deleted, and is not sent.** Whoever
  sends reports reads all that wait and goes through them one by one, for as
  long as the network and the check of a repro take. `cig crash delete` in the
  meantime took a report away, and the sender still sent it. The one it had in
  hand it saved again afterwards, and so it was back. A sender now looks
  whether a report is still there before it is its turn, nothing that is saved
  about a report makes a deleted one again, and a deletion first lets a sender
  finish with the one it has in hand, for two seconds at the most.
- **On Windows, runs that use passes at the same moment wait for each other's
  state.** A run that read the pass state while another put a new one in its
  place could end with "the pass state cannot be read: Access is denied"
  (`E809`). It asks again now, for up to a second.
- **An error inside `${...}` is shown where it was written in a program made
  from another file.** The byte offsets of an expression inside a text counted
  from the expression's own start and not from the file's. cig shows a place by
  its line and column, which were right. A program made from a `.cigar` file
  looks its places up by offset (decision 0021), so a list read past its end
  inside a text on line 13 was shown on line 6. The lowering's version is 8:
  the tin's kept modules are made again once.
- **`cig run --explain-tiers` names both native codes of a run that had two.**
  A run that began on what the tin had for its script, asked for more while it
  ran and got it (decision 0015) spoke of the second alone: "came while the
  script ran". That read as if the code `cig cherry warm` had just made were
  not used. It says now what the run began on, and `--json` has it as
  `tiers.native.began_on`.
- **`E1011`'s page names the systems cig loads native code on today:** Linux
  and macOS on x86-64 and aarch64, and Windows on x86-64 (#398). It said Linux
  alone, and gave macOS and Windows as places where no program has any.
- **Removing a key from a large map costs what it costs in a small one** (#339,
  cigar-script#49; decision 0025). A map of more than 32 keys kept its entries
  in an `IndexMap`, and `remove` moved every entry behind the removed one up,
  to keep the keys in the order they were put in: 666,000 instructions for the
  first key of 20,000, 13.9 million for the first of 400,000. The table past
  32 keys is cig's own now (`src/shape/table.rs`). A removal takes the entry
  out where it lies and leaves a gap; when more than half of the entries'
  block is gaps, and more than 16, the block is closed up once. One removal is
  1,000 to 1,200 instructions at 1,000, at 20,000 and at 400,000 keys: the
  first key, the last, one at random, and in a loop over the keys.
  - A new index has each of its pages made once. The first version read a page
    before it wrote to it, and the system then makes it twice: 500 page faults
    more for a map of 50,000 keys.
  - No script reads a map differently. The keys are in the order they were put
    in, and a key that is removed and put in again comes last. The hash is
    what it was, SipHash 1-3 with keys drawn for the process, since a map's
    keys can come from outside.
  - No instruction more anywhere else. In user instructions, release against
    release: `maps` -2.2%, `words` -0.8%, `json` -0.1%, `csv` -0.1%; a map
    filled, read, walked, copied and printed, of 100 keys -0.1%, of 10,000
    -1.9%, of 1,000,000 -2.9%.
  - Memory is less at some counts and more at others. An entry is 32 bytes
    where it was 40, and the index has more buckets and doubles at other
    counts than the old one did. A million keys filled peak at 81.4 MB where
    they peaked at 95.0; 600,000 keys, just past a power of two, at 63.1 MB
    where they peaked at 56.9.
  - A map that shrinks gives room back: an index or a block with room for four
    times what it holds is made anew smaller at the removal that finds it so.
    Before, a map kept its room until it was cleared.
  - The module's model test holds the table to an `IndexMap` through random
    histories, now with keys taken out in runs and the gaps closed up at any
    step, and the table has tests of its own with hashes the test chooses.
    Eleven faults planted one at a time are each caught.

- **A text is read for its characters once** (otmof-ops/cigar-script#49).
  `s[i]`, `s.slice(a, b)`, `s.len()` and `len(s)` find a character by its
  place, which in a text of one byte a character is where its byte lies. To
  know that the text was read whole, at every call. A text remembers it now,
  for everyone who holds it, and so does a part of it. A loop over the 40,000
  characters of a text by their places takes 29 million instructions where it
  took 783 million, one that asks `len` at every turn 28 where it took 1,116,
  and one that takes a slice of eight at every place 80 where it took 404. A
  text with wider characters is walked as before, and so are the first 64
  places of a text nobody has read, so that a look at the start of a long one
  stays a look. Reading a text's length costs one instruction more: 1.2% of a
  program that only looks words up (`words`), nothing of most.

- **One calling convention for native code on a processor, on every system**
  (#349; `docs/research/loaders.md`). Entries, bodies, the helpers' table and
  the functions between native code and the VM are declared with System V's
  convention on x86-64 and AAPCS64 on aarch64, in one macro of `cig-native`, so
  what `cig-cherry` and `cigcompile` make for a processor is the same bytes on
  Linux, macOS and Windows. No instruction of cig changes on Linux. A Windows
  build for x86-64 has no red zone.
  `cig-native`'s tests hold the convention on every system with code linked
  into the test program, and its example `loader_probe` asks macOS and Windows
  what they let a process do with machine code, a question a child process.
- **Native code can have a function in place that makes functions** (#339;
  decision 0018). What a function value captures is a copy of what its maker's
  registers hold, so the VM makes it from the registers of a call in place, with
  no frame. A loop that makes a function in each turn and calls it takes 0.535 of
  the cycles, warmed. One that captures what its maker captured itself is made
  with a frame, as before.
- **Native code on Windows and on macOS** (#349;
  [decision 0024](docs/decisions/0024-native-code-on-windows-and-macos.md)). A
  stage `c` program compiled for Windows on x86-64, or for macOS on Intel or on
  Apple silicon, runs its machine code, where it ran its bytecode. `cig cherry warm` keeps
  native code for a script there, and every later run loads it, where it said
  "cherry is not on this system".
  - **Nothing has to be asked for,** and `CIG_NATIVE=0` turns it off as on
    Linux. A program prints, fails and counts its steps as it did.
  - **Where the system refuses, the bytecode runs:** under Arbitrary Code Guard
    on Windows, or any policy that forbids new code. That is no error.
  - **On macOS a script is warmed by its own runs, as on Linux:** a run that
    agrees with its kept profile starts the compiler and does not wait, and a
    run that goes on gets its native code before it ends. That process puts
    itself in the background state, so it gives way on the processor and on
    the disk, and the compiler's processor time has the kernel's limit.
  - **On Windows too.** The process a run leaves behind takes the idle
    priority class and shows no window, and the compiler it starts is in a
    job that holds it to that class and to its limit of processor time, also
    when the process that started it is gone. A program that reads a run's
    output to its end is not held up by it: the process closes the run's
    streams first. The lowering a run leaves behind there (`cig __lower`)
    gives way and lets go in the same manner now.
  - **On macOS a script's runs are timed with and without their native code,
    as on Linux,** and a run that lasts tries its functions (decisions 0012,
    0017 and 0023). A Mac with Apple's own processor has cores of two kinds:
    a run's time is held only against runs that ended on the same kind, and a
    run whose kind cannot be told is not counted.
  - **On Windows they are timed too, in cycles.** Windows' processor times
    move once in 15.6 ms, so a run's time there is the cycles the system
    charges its process, and a turn of a trial its thread's. A script's runs
    are only ever held to each other, so nothing else differs. A record of
    timed runs has its system in its name on Windows and macOS, as an entry
    has: a home that two systems share keeps one for each.
  - **Windows on ARM loads none yet.**
  - **How:** the code is read from its file once, held to its hash and copied
    into memory that is written once and can then only be read and run
    (`cig-native`'s `Mapped::of_bytes`): on Windows a section of the page file
    left with no handle and no name, with an unwind record; on macOS anonymous
    memory whose maximum protection is lowered. Linux maps as it did.
  - **An entry's name has its system in it** on those two, so the tin never
    takes an entry from another system. Linux's names are what they were, and
    no entry there is made again.
  - `cig cherry why PROGRAM` says that a compiled program has nothing to weigh,
    on every system.
- **A run says which loader its native code went through, and why some did not
  load** (#349). The run's record has `engine.loader` (`program-file`,
  `sealed-memory-file`, `page-file-section`, `anonymous-mapping`) and, where the
  system refused or the code is damaged, `engine.unloaded` with the loader's own
  reason; `cig runs <id>` shows both as a `loader` line. `cig run --stats`
  writes a counter's line for it, `native_loaded` (`docs/BENCH.md`).
  `--explain-tiers` says the reason in its `native code` sentence and as
  `tiers.native.unloaded`: a compiled program whose section the system would
  not map said "the program carries none, or none for this machine, or
  CIG_NATIVE=0 turned it off", which was none of the three. With `--verbose`,
  a `cig cherry warm` the system refused (`E2381`) names the loader before its
  error. A run that asked for no native code says nothing new.
- **A function the compiler's rule refused is tried** (#339; decision 0023). What
  pays is a model's guess. Native code the model wrongly took was found by a
  script's runs. A hot function it wrongly refused was never tried, since there
  was no native code of it to time. Now cig has one such function at a time
  built all the same, keeps it on its bytecode, and times it both ways inside a
  run. Faster, and it has native code from then on whatever the rule says. No
  faster, and it stays where it was and is not asked about again.
  - It is asked only when the compiler has given its answer on a settled
    profile, of a run of 11.3 million steps or more, and within a budget: when a
    try is asked, the script has spent a hundred times a question's cost on the
    bytecode in doubt, in the mean. A short script, one run once, and one with
    `warm` off or raised rights pay nothing.
  - `cig run --explain-tiers` and `cig cherry why` say of such a function what
    the trial measured and what holds now, and `--json` has it as `refused`.
  - Kept profiles are format 4 and entries of the native cache are format 4:
    both are made again once.
- **A pull request asks whether the default is still the fastest way** (#339). A
  job builds cig-compile's main on the pull request's cig and runs `cigcompile
  bench --auto` over five programs: what a user gets without asking beside the
  best of the VM, warmed and compiled. A report, until its rows come from the
  runners.
- **A program may carry what its native code was guessed from** (#339, step
  C3; cig-compile's decision 0022). Section `guesses` of a stage `c` program
  holds a profile's bytes: the types a `.cigar` file declares, as the compiler
  turned them into guesses. It is the compiler's and its `verify`'s. Nothing
  that runs a program reads it: a program with the section, whole, damaged or
  of another version, runs as the program without it (test
  `a_program_with_guesses_runs_as_without_them`). The record's `guessed` says
  how many functions have such a guess, written where any has. For the
  family's compilers: `program::GUESSES_SECTION`, `Record::guessed`,
  `Build::guessed`. Format: `docs/PROGRAMS.md`.

- **A name for a constant costs nothing** (#279, #339; decision 0022). `stick
  MOD = 1000003` at the top of a script was captured by every function that read
  it. It is the constant there now, as if it were written out, and a function
  that read nothing else from outside is called by its number. A loop that calls
  a function with two such names in it takes 0.21 of the cycles once it is
  warmed, and 0.81 on the bytecode.
- **Fields of maps of several shapes are found without their names** (#279, #339;
  decision 0020). A field instruction remembered the shape of the last map it
  read, so a loop over records of two kinds looked for the name in every turn.
  What it knew before is kept now, in a table that native code reads by itself.
- **Native code adds to a list in one question** (#279, #339; decision 0020):
  the value moves out of its register, or is shared, or is a constant, and the
  list stays where the script has it. A loop of pushes takes 0.75 of the cycles,
  and one over records of two to four shapes a fifth.
- **Native code can have a function in place that is called through a value**
  (#279, #339; decision 0019): one a function was given, one read from a table, a
  closure. It asks the VM which function a register holds, once for as long as
  the register keeps it, and reads what a closure captured where that lies. A
  recording remembers up to four functions for each such call, where it
  remembered one. Kept profiles and native code are made again once.
- **A program lowered from another file shows a run-time error where that
  file was written** (#339, step C1; decision 0021). A program of a medium or
  full CigarScript file runs the CigScript the file was lowered to, and showed
  an error's place there: the file's line number, with the lowered line's
  column, text and caret. `cigar run` put the place back by reading its
  program's error output; a compiled program had nobody to do that. Now such a
  program carries one more section, `written`: the file as written, and rows
  that say where each stretch of the lowered text was written in it (copied
  from the file, made in place of something in it, or appended after it).
  - The runtime shows the error from them: in copied text at its place, with
    a caret from its start to its end as written; in made text as the whole
    line it was made for; in appended text as before. `--json` gives `line`
    and `col` as written, and the run's record keeps the diagnostic as shown.
  - No start reads the section: it adds one entry of 64 bytes to the table a
    start reads, and an error about to be shown is its only reader. A program
    without it behaves as it did, byte for byte.
  - It is not required. A cig that does not know it skips it and shows the
    places as lowered. A section that does not read (its bytes, its rules, a
    newer version) never hides the program's error: the error is shown as
    lowered, with `= note: the place is shown as lowered: this program's
    written section is damaged (E1050): ...`; `CIG_VALIDATE=1` refuses such a
    program at its start.
  - For the family's compilers: `cigscript::written` (`Row`, `Kind`,
    `encode`, `section`, `section_of`, `Written`), `program::Loaded::written`
    and `program::sha256_hex`. `program::append2` refuses a `written` body a
    reader would refuse.
  - Format: `docs/PROGRAMS.md`, "A script lowered from another file".
- **Native code can have a function in place that works on lists and maps**
  (#256, #279, #339; decision 0018). It is what cig-compile needs to write such
  a function where a loop calls it. The call makes no frame: the VM makes one
  from the bytecode when somebody has to see it, which is where an instruction
  in there is the interpreter's, where native code stops in the middle, or for
  an error. Nothing changes in this build of cig but the interface: `cig-native`
  is at section version 3 and interface 7, and native code made for an older one
  is made again.
  - Where native code has the runtime write a map by a text (`m[k] = v`), that
    takes 137 machine instructions fewer, and a read 44.
- **A run that lasts tries its native code against its bytecode** (#256, #279,
  #339; decision 0017). Whole runs are timed with the native code and without
  it, which says nothing to a server that runs for a month, and not which
  function is slow. Now a run that has gone on for half a billion steps, a
  second or more, has one function at a time on its native code and on its
  bytecode in turns, and takes the time the processor worked. One that is
  slower with its native code has its bytecode back, and the kept profile has
  the next build leave it out.
  - Over a game loop, matrix products and work whose types change halfway it
    costs nothing that can be measured (0.998, 1.003 and 1.004 of the time).
    Every function tried there is faster with its native code.
  - A native loop comes back to the interpreter every 16 million steps, twenty
    to fifty times a second. That is how a run in one endless loop is tried,
    and how it gets better code when there is some.
  - `cig run --explain-tiers` says what was found (`tried` with `--json`), and
    its count of the steps in native code is exact now, where it was a floor.
- **A longer script's first run that goes on starts over on the VM** (#256,
  #339; decision 0016). A script over 4 KiB was on the tree-walker in its first
  two runs, however long they lasted, and while you edit a script every run of
  it is a first run. Now a run that has taken twice as long as its lowering
  will, and has changed nothing so far, lowers the script and begins again on
  the VM. What it has printed is not printed twice. The first run of a script
  of 19 kB that took 364 ms takes 50, its machine code included.
  - A run that ends before that costs what it did. One that ends just after it
    pays 0.7 ms (5 kB) to 11 ms (92 kB), once for each text of the script.
  - It stays on the tree-walker where it opened a `burn`, read standard input,
    slept, logged, lit a chain or touched a pass, and where it read a file or
    a clock and has printed something.
  - A script of up to 64 KiB that calls `time.sleep_ms` is lowered by its own
    first run, as a script of up to 4 KiB is.
  - `cig run --explain-tiers` says so (`started-over`, `lowered-waits`), and
    `cig runs <id>` has the step it started over at.
- **A run that goes on gets its native code before it ends** (#256, #279,
  #339; decision 0015). Until now a script had its machine code from its third
  run on: the first kept what it saw, the second asked a compiler as it ended.
  A run that has taken as long as the question will, 7 ms for a script of 2
  kB, now asks while it runs, goes on, and takes the code at its next sample,
  in the middle of the loop it is in. The first run of a matrix product takes
  0.39 of the time it took, `richards` 0.60, `mandel` 0.65, a game loop 0.67,
  `nbody` 0.80. A game's 99th-percentile frame is 14% shorter, its longest no
  longer than before.
  - The run never waits, and the compiler is a process of its own: one that
    crashes or hangs costs a compile and not the run. The other way, a
    compiler inside `cig` on a thread, was built too. It has the code 2.4 to
    4.4 ms sooner, once a script, and is 1.66 MB longer; and three of five
    ways a compiler can fail took the script with it.
  - A run asks again when its bytecode has gone on for as long again and it
    found something new, so code follows a program whose work changes.
  - It names the functions it is in when it asks, and the compiler gives each
    of them a way in at every loop's head. The first run of a loop of 60
    million turns, in a function that is called once, takes 213 ms where it
    took 628.
  - `cig run --explain-tiers` says that the code came while the script ran,
    and from which step on; `--json` lists the questions
    (`tiers.native.asked`).
  - A script whose first run got its code this way has no run on the bytecode
    to hold the next ones to (decision 0012): the fifth run after it is one.
- **A script's own `stick text` is not the module `text`** (#382). The check
  refused `text.len()` with E307 where the script had given the name `text`,
  or that of any other module, to something of its own by `stick`. It took
  what cig calls so for what cannot be assigned to. The same went for a
  burn it asked for (E303) and for what it says of a shell's arguments.
- **A back end you choose.** `cig-cherry` has two that make machine code:
  cig's own, which is called **cig Flint** (otmof-ops/cig-compile#144), and
  Cranelift. `cig cherry warm --backend flint` or `--backend cranelift` says
  which one a script's native code is made by, `CIG_BACKEND` says it for one
  run, and `cig config backend NAME` for every script. `auto`, the default,
  leaves it to the compiler. A name the compiler does not list compiles
  nothing and says which ones it has. `own`, what Flint was called before it
  had a name, is a usage error (`E800`) that says the new one. With a
  compiler that has no choice to offer nothing changes: it is asked what it
  was asked before.
- **A run's record says what made its native code**, by the generator the
  kept entry names, and `cig runs <id>` shows it. A compiled program's record
  has room for its back end (`backend`), the run's record repeats it, and
  `--cig-program` shows it.
- **The heap of cig's static builds is a crate** (`crates/cig-heap`), so that
  `cig-cherry` can have it too: mimalloc with its first megabytes in small
  pages, and one line in a `main.rs` that takes it. `crates/cig-copy` has the
  same line. Nothing changes in `cig`: a run takes the same instructions.
  With both, `cig-cherry` compiles cigo's 20,664 lines in 0.60 of the
  machine's cycles, `nbody` in 0.57, and 75 mostly tiny programs in 0.84.
- **Loading native code makes no room for what it does not read** (#339,
  otmof-ops/cig-compile#144). The tables of a script's native code are read
  before its code and without it. cig asked for a buffer as long as both, and
  past 64 KB the system cleared 2 MB for it at every start. A run that loads 94
  KB of native code in 32 functions takes 0.76 million fewer cycles, 30% of what
  loading it cost.
- **A release is built from a profile of what cig runs** (#243, #339; decision
  0014). It is built once to count, runs the repository's scripts, and is
  built again from the counts (`scripts/build-release.py`). On 50 programs that
  took no part in that, a script takes 13% fewer cycles in cig, 10.7% with the
  kernel's; `trees` takes 19% fewer, `fib` 13%. None is slower. The binary is
  11% smaller. ARMv7's is cross-built and cannot be trained, and Windows on
  ARM's counts cannot be read by the toolchain: those two stay as they were.
- **A start asks for the pages it writes to at once** where each was a page
  fault: 113 of a one-line script's 301. A start on x86-64 Linux takes 3% fewer
  cycles.
- **`cig cherry warm` asks a compiler it knows nothing.** Every warm hashed the
  compiler's 19 MB file and had the compiler hash itself, 96 of the 108 million
  cycles of warming a small script. Where the file is as the last warm left it,
  and is the compiler and no launcher, neither is done.
- **A condition's `and`, `or` and `not` are jumps** (#339,
  otmof-ops/cig-compile#152). `if a > 0 and c >= a` made a value of each
  comparison, tested it, made another of the `and` and tested that: six
  instructions, now three. What is evaluated, in what order, and where an
  error is raised is as it was. On the VM, in machine instructions a turn:
  `if i > 5 and i < 9` 198 → 104, `if f or i > 5` 236 → 132, `if s == "x" or
  s == "y" or s == "b"` 392 → 294, `while j < 3 and not f` 885 → 649, and
  `mandel` executes 7.5% fewer as a whole. As native code `mandel` executes
  15% fewer. The lowering's version is 7: what a cig kept of a script is made
  again.
- **A function writes a variable it captured without leaving the VM's fast
  loop.** `total += x` in a function, where `total` is declared outside it,
  took 500 machine instructions and takes 174; a plain `k = i` took 405 and
  takes 80. The loop read such a variable and left every write to the general
  path.
- **`xs[i] += v`, `r.k += v` and `o?.k` cost what they say.** Before each of
  them the lowering asked builtins what the operands were and compared the
  names of the types, and for `o?.k` it looked through the map's keys. Each is
  now one read, what it computes and one store. On the VM, in machine
  instructions a turn: a list's element 1,139 → 289, a record's field 752 →
  225, a map's key 1,339 → 381, an element of a list in a list 1,240 → 388;
  `o?.k` 1,649 → 147, and 212 on null (521) and 406 for a key that is not
  there (1,680). Native code reads and writes them where they lie, as it does
  the long forms. What each raises, and where, is as it was.
- **Native code looks at what lies inside a list or a record where it lies**
  (otmof-ops/cig-compile#150, #339; decision 0013). `cig-native` has two
  helpers that take an address in place of the one that took registers:
  `look` gives a view of the list or the map a value holds, and `take` puts
  a value in a register, shared. A third, `captured`, says where the value
  lies that a captured variable holds. The interface is 6: a program built
  before runs its bytecode on this cig, and a script warmed before is warmed
  again by its own runs.
  - With the compiler that uses them, a field of a record in a list
    (`rows[i].x`) is 88 machine instructions where it was 259 as native code
    and 248 on the VM, and `richards` runs in 0.36 of its bytecode's cycles,
    where its native code was the slower of the two.
  - A captured variable that is counted up is 45 machine instructions a turn
    where it was 652, and `nbody`, which works on a list it captured, runs in
    0.60 of its bytecode's cycles with that and in 0.73 without.
- **A script's text is hashed once a run, and on ARM by the processor's own
  instructions.** Every run takes the sha256 of its script for the record and
  the tin, and took it a second time to look for the script's last good
  version. A run of a 612 KB script is 1.6 million instructions shorter, of
  22.8. On aarch64 the hash was computed in software: `sha2` uses the
  processor's instructions there only when it is asked to, and on Linux and
  macOS it is now. That brings in one crate, `sha2-asm` (MIT).

- **A script's own runs decide whether it uses its native code** (#339,
  phase 3b; decision 0012, `docs/research/learning.md`). cig times the runs of
  a script it has native code for, holds them to runs on the bytecode alone,
  and stays with the faster. A clear winner is settled by its fourth run.
  Where it is not clear each run draws its path, for 83 runs at the most, and
  a script that is slower with its native code goes back to its bytecode.
  - Of the 25 benchmark programs that is `richards` (1.08 of its bytecode's
    time on this machine, 1.25 on an ARM one). cigo, warmed by hand, was
    slower in all thirteen commands, by 1% to 10%.
  - Over 4,976 recorded runs both are found in every trial but one in a
    thousand. A script's first hundred runs cost 0.49% more than its best path
    would, in the mean of forty cases. Two equal paths are taken for unequal
    once in 37,000 runs.
  - `cig run --explain-tiers` and `cig cherry why` say how it stands, `cig
    cherry reset [<script>]` forgets it, and `cig config warm off` stops it.

- **A function value is one block of memory** (#302, #339;
  `docs/research/closures.md`). A turn that makes a closure and calls it
  takes 0.79 of the instructions it took on the VM and 0.69 of the cycles.
  A closure was three blocks: the function, the list of what it captured,
  and a cell for each variable. It is one, with the variable in it, and one
  more where it captured two or more.
  - **A captured variable is shared only where something writes it after the
    closure is made.** Any other is a copy, which a script cannot tell from
    the variable.
  - **On the tree-walker** a function no longer copies the names of its
    parameters each time it is made.
- **What a script still holds when it ends is left to the system** (#302).
  A table read from a file and alive at the end was taken apart value by
  value, just before the process ended. `json` and `regex-ish` of
  `bench/compute` run 0.94 of the instructions they ran, `csv` 0.95,
  `strings` 0.96, on the VM and the tree-walker alike. The journal, the
  locks and the run's record end as they did.
- **The VM's loop lies the same in every build** (decision 0011). It starts
  on a line of 64 bytes, and no jump of the binary lies across the end of
  one. Before, any change anywhere could move it to where the processor
  runs it badly: one build took 1.25 times as long as another for the same
  instructions of one program. The x86-64 binary is 2% larger.

- **A start takes a fifth less time** (#306, #339). `cig run` of a one-line
  script takes 0.79 of the time it took and 0.65 of cig's own
  instructions, and a compiled program starts in 0.94. `cig run` started
  0.2 ms slower than a compiled program does, which was most of what held
  it from the best path on a short script. Of that 0.04 ms is left against
  the program as it was, and 0.08 as it is. Nothing a run does or says has
  changed.
  - **A plain `cig run` line is read by hand.** cig made all of its
    commands, with their flags and their help, before it looked at the
    line. A line that names a script, and flags cig knows, once each, is
    read without them. Any other line is read as it was and answered in
    the same words, and a test holds the two readers to one answer over
    91,000 lines.
  - **A process that is done ends.** It ends on the thread that ran the
    script, with no wait for another to wake. And on the musl builds, which
    have an allocator of their own, the memory is no longer given back in
    twenty pieces to a system that takes all of it back a moment later.
  - **Each thing is looked for once, and read in one piece:** the
    `.cig-version` in the folders above the script (twice until now), the
    script, cig's own file, who the process is.
  - **A home keeps the mode its owner gave it.** Writing the run index set
    the home to `0700` twice a run, also where `tin_perms = off` says to
    leave it. What a loose home means is asked once, when a run begins, as
    it was.

- **What a script does with values takes less time** (#339, R5; decision
  0010, `docs/research/values.md`). The bytecode VM runs the programs of
  `bench/compute` that do more than start in 0.83 of the time it took, and
  the tree-walker in 0.77, by the geometric mean over 21 of them (`richards`
  0.56 of its cycles on the VM, `sieve` on the tree-walker the same). Nothing
  a script can see has changed.
  - **A value is 16 bytes where it was 24.** A string was the one kind that
    needed more: it is one word now, `cig_native::text::Text`, a pointer to
    a block with its count, its length and its text. An entry of a map is 24
    bytes where it was 40.
  - **A value goes from function to function in two of the processor's
    registers.** It went through memory, written as a byte and a word and
    read back as one piece, and a processor waits some twelve cycles for
    that. The compiler does it by itself when a value's word is of one sort
    whatever its kind, so a float is kept as its bits and a bool as a word.
  - **A new list and a new map are made in their own block** and not on the
    stack and copied.
  - **The VM's fast loop keeps in registers what every instruction needs:**
    where the frame's registers are, and the pc. What is rare is out of its
    way, and no instruction is asked anything before the jump to its code.
  - **`E514` stays where it was.** A list or a deep recursion is refused at
    the length it always was: a value is counted against the ceiling at its
    old size.
  - **Machine code kept before is made again.** Its registers were 24 bytes
    apart (interface 3; now 4), so a script that was compiled by its own runs
    or by `cig cherry warm` runs its bytecode until its next runs have had it
    compiled. A program built at stage `c` carries its own runtime and is not
    touched.
  - CI holds the string's `unsafe` to both of Miri's models of borrowing.

- **A person can ask which path a script took, and why** (#339). `cig run`
  picks between the tree-walker, the bytecode VM and native code that
  `cig-cherry` made from the script's own runs, and until now nothing
  said which. Two ways to ask:

  - **`cig run --explain-tiers <script>`** says after the run, on
    standard error and after everything else the run prints: the engine
    and the reason for it (the module was kept, or lowered now; the
    script is longer than 4 KiB and this is its first or second run; the
    lowering refuses it, with its reason; `--engine tree`, `CIG_ENGINE`,
    `--no-check` or `auto_lower = off` said so); the native code (how
    many functions, how many bytes, made on or before which time (an
    entry's file keeps no exact one), by which compiler's
    version line, from the profile its own runs kept, another profile or
    none; or none, and the first reason that holds: not for this
    machine, turned off, another compiler's, no function warm, the
    profile has not settled, no function hot enough for a script this
    long, no compiler a run may start, judged and nothing kept, tried
    three times and stopped); for each function that was warm in the run
    or has native code, its name and line, its steps on the bytecode and
    in native code, what its native code gave up in the run and what the
    profile holds against it from earlier runs; and what comes next.
    What is said is of that run: everything is read before the run keeps
    or starts anything, so the run that has the script compiled says it
    ran on the bytecode. With `--json` it is one object, `{"tiers":
    ...}`, on standard output after the run's own (keys in
    `docs/BURN.md`). The script's output, exit status and record are the
    same with the flag and without. A stream, a dry run and a compiled
    program (which takes the flag among its own run flags) get one
    sentence each.
  - **`cig cherry why <script>`** asks `cig-cherry` what it makes of the
    kept profile now (`entries --auto --report`, and `bodies` where that
    gives nothing to weigh) and prints it a function a line: how hot it
    was in one run, what native code would save a run and cost to carry,
    compiled or left out and the compiler's reason; then the script's
    sum against what a compile costs once, and where the script stands
    (kept, judged, not settled, not hot enough, a compiler only `PATH`
    names). Numbers are machine instructions by the compiler's count,
    rounded to two figures. With no profile kept it says what the script
    lacks: a function is sampled each 16,381 steps, and four samples in
    one run make it warm. It keeps nothing, trusts no compiler, judges
    no profile and moves no file's time. A stream, a compiled program
    and a script the VM does not run get `nothing to weigh in <script>:
    <why>` and exit 0.
  - `cig doctor`'s line for the last failure of a warming names `cig
    cherry why <script>`.

  A function's line counts steps and not entries into native code: the
  VM keeps no count of entries, and none was added. A run without the
  flag reads nothing of this.

- **A `for` takes its next item in the fast loop and starts without
  leaving it, a copy from one variable to another is written where its
  kind is known, and one character of a string is no new string**
  (#339, #243). Counted on the VM, a turn of `for x in xs { t = x }`
  over 1,000 items was 280 instructions where a range's was 134, and a
  loop was dear to start and end: 527 with an empty list, and 882 with a
  range of one number (320 and 382 now).
  - **The next item is the fast loop's own.** `iternext` on the list
    `iterprep` leaves is run by the loop's first tier, the item copied
    into the loop's variable where it lies; it went through the second
    tier and a function of its own, 85 of the 280.
  - **Starting a loop.** `forprep` and `iterprep` over a map or a
    string left the fast loop for the general path and came back; both
    are the second tier's now. A loop that runs again writes its
    snapshot over the list its last run left, when nothing else holds
    that list: no block taken and none given back, and a number in it
    is no longer dropped by a call. The snapshot is still taken when
    the loop starts: a script that changes what it walks sees what it
    saw.
  - **`mov`,** the instruction behind `t = x` and behind every argument
    of a call with two or more, copies its value into the register
    where its kind is matched: 34 instructions for an int were 19 of
    the copy's own work put together on the stack and written whole.
  - **`xs + ys` of two lists** is the fast loop's second tier's, as
    `a + b` of two strings is: it left the loop for the general path,
    and the list it made was grown twice.
  - **One string for each one-byte character,** made once a thread,
    the first time one is handed out, and shared from then on: by
    `for c in s`, `s[i]`, `s.chars()`, `s.split("")` and a slice of one
    character. Each was a block (two, where the character went through
    a `String`) taken and given back. A character of more than one
    byte is a string of its own, as before.
  - **In the library.** Two lists or two maps are compared with nothing
    kept until one of them holds a list or a map (a block was taken for
    every `==` of two lists). `str(v)` writes its text once, and a
    string is itself. `s.slice` makes no list of the characters, and
    all of a string is that string. `xs.contains` compares two ints
    where it meets them.
  - **Counted,** instructions a turn on the VM, before and after:

    | a turn of `for x in ...` over | 1 item | 4 | 64 | 1,000 |
    |---|---|---|---|---|
    | a range | 1,015 to 500 | 354 to 214 | 147 to 124 | 134 to 119 |
    | a list | 946 to 559 | 446 to 256 | 291 to 162 | 280 to 156 |
    | a map (its keys) | 1,422 to 643 | 593 to 321 | 342 to 228 | 330 to 227 |
    | a string (its characters) | 1,638 to 665 | 805 to 338 | 557 to 231 | 529 to 225 |

    | a form, in a loop | before | after |
    |---|---|---|
    | `for x in xs { t = x }`, four items, whole | 1,707 | 948 |
    | `xs + xs`, four items each | 1,363 | 729 |
    | `a.slice(0, 1)` | 944 | 582 |
    | `xs == [1]` | 620 | 473 |
    | `str(n)` | 555 | 412 |
    | `xs.contains(3)` | 491 | 357 |
    | `m.get("k", 0)` | 555 | 472 |
    | `m.has("k")` | 518 | 436 |
    | `a.starts_with("a")` | 415 | 383 |
    | `xs.push(1)` and `xs.pop()` | 678 | 663 |
    | `a + b` of two strings | 333 | 323 |
    | `a[0]` | 274 | 205 |
    | `yes and n > 3` | 215 | 187 |
    | `yes or n > 3` | 137 | 109 |
    | `a == b` of two strings | 102 | 94 |
    | `a == "cd"` | 107 | 99 |
    | `a != "cd"` | 142 | 134 |
    | `t == null` | 74 | 66 |

    Of the other forms counted (51 in all), `if a == "cd"` is 107 to
    99, `a + "cd"` 339 to 329 and `"cd" + a` 333 to 323. Nine pay one
    instruction, for the list join's place in the second tier:
    `len(xs)`, `xs.len()`, `a.len()`, `m.len()`, `int(a)`, `a.upper()`,
    `"${n} x"` and the two literals, 0.2% to 0.4%. The rest are what
    they were.
  - **Programs,** in instructions against the build before, on the VM:
    `richards` 0.905, `sieve` 0.917, `nbody` 0.939, `json-deep` 0.961,
    `dispatch` 0.963, `words` 0.965, `spectral` 0.970, `closures` 0.972,
    `deltablue` 0.974, `mandel` 0.984, `strbuild` 0.986, `csv` 0.986,
    `strings` 0.987, `regex-ish` 0.992, `fannkuch` 0.993, `lists` 0.994,
    `trees` 0.996; the 25 together, by their geometric mean, 0.979. On the
    tree-walker, which takes the keys, the characters and the library from
    the same functions, none moves by a tenth of a percent. No program
    runs more than 1.0001 times its instructions on either.
  - **Memory.** A thread that hands out no one-byte character has no
    table of them. A loop's list of what it last walked stays in its
    register until the register is written, as it did, and its room is
    used again. A walk that needs less than an eighth of that room gives
    back all of it past 1,024 items, so a loop that once walked ten
    million does not hold their room through the short walks after it.

- **What a run leaves behind gives way from the moment it is there**
  (#290). The second run of a script over 4 KiB starts `cig __lower`, and
  the run whose profile has settled starts `cig cherry __warm`; each gave
  way to everything else once it had started, 0.6 ms in. The run now
  gives it the idle scheduling class itself, by its process id, as soon
  as it has started it (Linux; the lowest priority on other Unix
  systems). A 500-line script's second run, against the tree-walker's
  2.43 ms: 3.01 ms before and 2.54 with it, where a CPU is free, and with
  every process held to one CPU 2.91 and 2.74 against 2.13; 1.26.0 takes
  4.40 and 4.51 (medians of 101).
- **A cig binary says in its bytes which bytecode it reads,** beside the
  stages of program it runs (`cig-runtime-bytecode=3`). cigcompile asks
  it before it builds. Between two releases a cig built from the source
  has the version of the release before it and may write bytecode that
  release cannot read: `cigcompile` made a program of it that ended with
  `E1050`. `E1012` is its refusal of `--stage b` and `--stage c` for such
  a runtime (`cig explain E1012`).

- **A script that settles is warmed by its own run** (#339). Until now a
  script ran as native code only after somebody typed `cig cherry warm`.
  Now the run that finds the profile it keeps settled, with a function
  hot enough in one run to pay for the question (four samples in a script
  of up to 75 kB, more in a longer one), starts a process as its last act
  and does not wait (`ps` shows `cig cherry __warm --background --
  <script>`): a hidden command that takes the lowest priority there is,
  asks `cig-cherry` what pays by what the runs measured (`--auto`, with
  the kept profile), and keeps the answer by the code `cig cherry warm`
  keeps one with. Neither the run nor the process prints anything: a
  failure is one line of `cig doctor`.

  - **Once, and three times at the most where it is stopped.** The
    process writes into the profile that it set out before it starts the
    compiler, and a verdict over that when it has one. A verdict stands
    until the script's text, what its runs find, the compiler's bytes or
    cig's version changes; which functions are settled, and the dates of
    a compiler whose bytes are the same, change nothing. Where no
    verdict came (the process was stopped, the compiler ran out of time,
    there was no room to start it, the lock could not be taken), a later
    run starts it again, three times in all; then `cig doctor` says so,
    and `cig cherry warm <script>` does it while you wait.
  - **Which compiler is started with nobody asking:** the file a `cig
    cherry warm` ran, where it lies, or a newer one in cig's own places
    (beside the `cig` executable, `$CIGSCRIPT_HOME/bin`,
    `~/.cigscript/bin`); with none trusted, one in cig's own places.
    Never one that only `PATH` names, never one at another path than the
    trusted one's, never a changed file outside cig's own places (`cig
    doctor` says it changed), and only a file and a folder that are the
    user's or root's and that nobody else can write, a link followed to
    where it ends (`cig doctor` says where one is passed over, and to
    install it with `ciginstaller` where the folder is not the user's).
    A compiler without the line `auto 1` in `--versions` is not asked.
  - **What it holds and how long it may take:** the process closes every
    descriptor it was handed above its three standard streams, which are
    the null device; its compiler is held by the kernel to its own CPU
    time (10 seconds to say what it is, 60 a question), and by the clock
    only to an hour. `cig cherry warm` keeps its limits by the clock.
  - **The setting:** `cig config warm on|off|wait`, default `on`.
    `CIG_WARM` counts where the file does not set `warm` (`0`, `false`
    and `off` turn it off there); for one run, whatever the file says,
    `CIG_NATIVE=0`. `wait` makes the run wait for the process, for tests
    and benchmarks.
  - **What it costs, counted:** a run with no function that warm executes
    about 80 instructions more than before (of 1.26 million for
    `hello`), none of them in the script's own work; the run that asks
    and starts the process about 53,000 more than one that does not;
    a later run that finds its profile judged about 13,000. A look
    hashes the compiler and asks it what it is once; the trust record
    then keeps both.
  - `cig cherry warm` now judges the kept profile, whichever profile it
    handed the compiler (`--profile FILE` and `--no-profile` too), so no
    run starts a compiler behind what a person did.
  - The `cig __lower` a run leaves behind takes the lowest priority
    first, as the new process does: on one CPU the next run no longer
    waits behind a lowering nobody waits for. One that a run waits for
    (`auto_lower = wait`) or that somebody types keeps its priority.
  - The tin: `tin/native/warming.lock` (one process at a time) and
    `tin/native/last-failure` (the doctor's line). A kept profile's
    `judged` is a word made of cig's version, what the compiler is
    handed, who the compiler is and where, and a verdict or a count of
    tries; a profile judged by nothing reads as before. The native key's
    file keeps, after the compiler it trusts, the last four marks of its
    file and what it hashed to and answered; a record without them reads
    as before, and an older cig reads one with them as trusting no
    compiler until its next `cig cherry warm`.

- **Compiled code finds a record's field with no multiply** (#339;
  `cig-native` interface 3). A field instruction keeps, for its site, the
  shape of the last map it found its field in, and native code read the
  field's place there, asked with each map how far one value lies from the
  next, and multiplied. The site holds the distance itself now, so a field
  of a map of that shape is one compare, one load and one add. How far
  apart a map's values lie is no longer something native code is told.
  - The question native code asks of a map is answered from the map's row:
    34 machine instructions, where it took 40 on 1.26.0 and 63 when small
    maps became rows (#243).
  - `richards`, warmed, runs 0.888 of its bytecode's instructions where it
    ran 1.004, and `nbody` 0.341 where it ran 0.366.
  - Native code compiled for interface 2 is not used by this cig, nor code
    for this one by an older cig: a script is warmed again.

- **A lowering left behind by a run no longer holds what the run's caller
  had open** (a fix a job could notice; wrong since 1.26.0). The `cig
  __lower` that a second run of a script leaves behind inherited every
  open descriptor of the run, and so of whoever started the run: under
  `flock -n 9 cig run job.cig` the lock stayed held until the lowering
  was done, so a scheduler's next job could be skipped; a test harness
  that hands its children a pipe on descriptor 3 waited on it. The
  process now closes every descriptor above its three standard streams
  first (`close_range`, or the system's list of open ones where the
  kernel has none). A `cig __lower` that somebody types, or that a run
  waits for, keeps what it is handed.

- **A script of up to 4 KiB runs on the VM from its first run** (#339).
  Under `auto`, the default, it took three: the tree-walker twice, with a
  `cig __lower` started by the second that lowered the script and kept its
  module. Now the first run of a short script lowers it, keeps the module
  and runs it on the VM. A longer script goes as before.
  - **Against 1.26.0, a script that computes gains from its first run:**
    the 25 benchmark programs execute 0.48 of the instructions their first
    run took, `mandel` and `loop` 0.18.
  - **A script that computes nothing pays 0.2 to 0.4 ms, once** for each
    text it has had: `hello`'s first run goes from 1.69 to 1.85 ms, a
    script of 3,468 bytes' from 1.90 to 2.31. Its second run is 0.1 to
    0.3 ms shorter, because it starts no process. After three runs both
    have taken the same time, and the machine has done 0.6 of the work.
  - `auto_lower = off` leaves a script nothing has lowered on the
    tree-walker, its first run included. A script from a stream leaves
    nothing in the tin, as before.
  - The counts, the times and the kits that made them:
    `docs/ENGINES-FIRST-RUNS-2026-12-23.md`. Why 4 KiB, and which bar it
    sets aside: decision 0002, the last addendum.

- **A script is lowered for an eighth to a tenth of what it cost** (#339,
  #290). Before the VM runs a script, cig turns it into an intermediate
  code, runs five passes over it, writes the bytecode and verifies it. That
  took 126,000 machine instructions for each line of source, and little of
  it was the lowering: half was the check that runs after every pass, a
  third was a keyed hash over small numbers the lowering gives out itself.

  | | lines | instructions before | now |
  |---|---:|---:|---:|
  | one `exhale` | 1 | 283,844 | 37,582 |
  | `examples/lab-pipeline.cig` | 105 | 12,559,761 | 1,653,068 |
  | `bench/engines/lines-500.cig` | 500 | 63,265,078 | 6,415,040 |
  | the largest script at hand | 20,992 | 3,868,826,368 | 454,538,078 |

  - **The checks hold every rule they held, and look at what a pass
    changed.** A pass is handed the module through a type that lends all of
    it to read and a function's body to write, and notes each body it
    lends; there is no other way to write. After a pass that was lent
    nothing, nothing is checked; after one that was lent some bodies, those
    functions are, and what a rule reads of the others is what the check
    before kept. An error is still every rule that is broken, in the same
    words and order, and a pass that breaks one still sends the script to
    the tree-walker.
  - **The writer asks plain tables.** Where an instruction stands, what is
    around it, who reads a value and what was decided for it lay in some
    thirty hash tables, made anew for every function. One walk fills one
    table for the module now, and a function's lists are as long as its
    values. The constants of the pool stay behind the standard keyed hash:
    their text is the script's own.
  - **The bytecode is verified once,** where the lowering verified it and
    dropped the proof, and its caller verified it again; and its verifier
    lays out a function's graph only where something in it leads back.
  - **The standard library's names are looked up where they lie.** The
    lowering and `cig check` each built every module's table first, for the
    few names a script uses: 146,000 instructions of every start's check.

  The bytes do not change: over every script at hand and 6,006 generated
  ones the old and the new lowering write the same modules, print the same
  intermediate code after each pass and say the same; and they refuse the
  same things in the same words and the same order over 654,269
  intermediate modules and 339,279 bytecode modules broken at random.

- **A map of up to 32 keys is a row of its entries, and a key is the
  string the script holds** (#243). A map was an `IndexMap<String, Value>`
  whatever its size: every map made a hash table, every key put was
  hashed and copied into a `String` of its own, and none of that hashing
  was used by a map of up to eight keys, which was looked through in
  order anyway. Now a map of up to 32 keys, as many as a shape has, keeps
  its entries in one row, each a key and its value, with no table and no
  hash, and a key is looked for by walking the row; a larger map keeps
  the table, and so does one that takes a key of more than 24 bytes past
  its eighth entry, so that long keys which look alike (paths,
  timestamps) are hashed as they were. A map with a shape is always a
  row. A key is an `Rc<str>`, shared and never copied: the constant of
  the script that named it, the string a script computed, a key of the
  map this one was copied or merged from, the key `for k in m` and
  `keys()` hand out. Order, equality, printing, JSON, CSV, the journal,
  errors with their positions and the step count are what they were.
  - **What a record costs,** in instructions a loop turn on the VM:
    `t = {k: n, w: 2}` 1,782 to 889; `t = {}` then `t[a] = n` 1,453 to
    741; `m[key]` 143 to 125; `m.has("k")` 533 to 518; `m[key] = v` 225
    to 206. A two-field record is two blocks, the map and its row,
    where it was six.
  - **`json.parse` and `csv.read` make a repeated key once.**
    `json.parse` and `json.load` read their text in one pass, with no
    document built in between, and an object whose key at some place is
    the key the object before it has at that place shares that string:
    one compare a key, and no table of the keys seen. A row of
    `csv.read` and `csv.parse` shares its header's names. An object of
    an array is two blocks after the first, and a row of a table the
    map, its row and a string a field.
  - **Programs,** in instructions against the build before, on the VM
    and on the tree-walker: `json` 0.708 and 0.762, `csv` 0.804 and
    0.866, `json-deep` 0.826 and 0.889, `maps` 0.858 and 0.951,
    `dispatch` 0.967 and 0.998, `words` 1.001 and 0.964; the 25
    together, by their geometric mean, 0.963 and 0.975. Peak memory:
    `json` 64.9 MB to 48.3, `csv` 33.3 to 25.2, `maps` 22.2 to 19.4.
    cigo's thirteen commands run 0.977 to 0.9993 of what they ran
    (`--version` 0.979).
  - **What costs more.** A field read by a site that knows the map's
    shape is 1 instruction more and a field written 2 (`m.k` 98.8 to
    99.8, `m.k = v` 80.8 to 82.8). `nbody` runs 1.007 times its
    instructions on the VM and `richards` 1.003; no other program of the
    25 is over 1.002 on either engine. A map of 9 to 32 short keys is
    looked through where it was hashed: a key the script computed is
    found in about 125 instructions where it is the first key and about
    610 where it is the last of 32 keys of one length (a hash finds it
    in about 390); with keys of several lengths the last of 32 is about
    320. A program that makes few maps peaks 128 kB higher: the same
    memory of its own, and more of the larger binary's pages read in.
  - **For what builds against the library** (`cigscript::shape`):
    `Entries` no longer derefs to an `IndexMap`; it has `len`,
    `is_empty`, `iter`, `keys`, `values`, `get_index`, `first` and `last`
    of its own, and a walk gives `(&Key, &Value)` with `Key = Rc<str>`.
    `insert` and `insert_full` take a `Key`; `add_field` and `add_known`
    take a `&str`, a `&String` or a `&Rc<str>` as before, and share the
    last; `add_known` no longer puts over a key that is there;
    `reshape` gives the entries back as `&mut Entries`; `into_inner`
    copies each key into its `String`. New: `set`, `field`, `field_mut`,
    `unshaped`, `like`, `RECORD`. `Value::map(IndexMap<String, Value>)`
    is unchanged.
  - Tests: 730 histories of every change a map has against an
    `IndexMap`, read every way after each step; the keys' strings by
    address; blocks a turn counted on both engines; the view native code
    is handed of records of 2 to 32 fields, and none of a table; long
    keys past a row's first entries; a script of maps of 0 to 1,000
    keys through every method, an error script and a step script, each
    with the output of the build before.

- **A call on one operand, an interpolation and a literal read their
  operands where they lie** (#243). A builtin call, a method call, an
  interpolation, a list literal and a map literal each took their
  operands from a window of registers: every operand was moved or loaded
  into the window first, and the answer moved out of it after. Moves and
  constants were 20 to 44% of the VM's instructions in `strings`,
  `regex-ish`, `words`, `maps`, `csv` and `json`. Every one of those
  operands lay in a register or was a constant already. Now:
  - **A function has a table of operand lists** (`lists`, beside its
    constants and its callees). A list is a row of 1 to 64 operands,
    each a register of the frame or a constant of the pool, and equal
    lists of a function are one entry.
  - **Five instructions name a list**: `callm.l A, K, L`, `callb.l A,
    B, L`, `interp.l A, L`, `listof A, L` and `mapof A, L`. Each reads
    every operand of its list where it lies and then writes `R(A)`,
    which may be one of the operands (`s = s.trim()`), and no other
    register. The window forms stay for what a list does not hold.
  - **The lowering** writes `interp.l`, `listof` and `mapof` wherever a
    list holds the operands (up to 64; a map of keys the script wrote,
    each once), and `callm.l` and `callb.l` for a call with one operand:
    a method on its receiver alone, a builtin of one argument. The
    answer is made in the register of the slot it is stored into, and a
    constant a list names is never loaded. A call of two or more
    operands keeps its window: a builtin takes its arguments side by
    side, a window has them so already, and standing two operands side
    by side for a list form cost the VM more than the two moves do
    (`xs.contains(3)`: 286 instructions of the VM's own as a window, 318
    as a list).
  - **The verifier** holds every list (`list-bad-length`,
    `list-register-out-of-range`, `list-const-out-of-range`), every
    instruction's index (`list-out-of-range`) and a `mapof`'s keys
    (`mapof-keys`), and reads a list's registers where it follows what a
    call left undefined (`read-before-write`).
  - **The VM** runs them in the fast loop's second tier and on the
    general path, with the window forms' errors at the same positions.
    One operand is handed to a builtin as it lies. `mapof` keeps its
    literal's shape at its site, and `callm.l` the shape of the last map
    it found with no key of the method's name. In the tier `callb.l`
    calls its builtin without `Interp::call_builtin` between. The first
    tier's dispatch and `run_fast` are the machine code they were.

  `cig_bytecode::names_register` takes the function's lists, and
  `registers_read` and `registers_written` say which registers an
  instruction reads and writes. The bytecode's format stays 3 (no
  release has carried it): a directory entry is 92 bytes, and a body has
  two more tables. The lowering's version goes to 5, so what an earlier
  cig kept of a script is lowered again.

  Measured in counted instructions a turn against a build of the same
  main (rustc 1.99.1, musl, one core, least of 5): `xs.len()` 316.8 to
  254.8, `len(xs)` 344.8 to 228.7, `m.len()` 388.8 to 270.8, `a.upper()`
  562.8 to 480.8, `int(a)` 430.8 to 311.8, `str(n)` 672.8 to 554.7, an
  interpolation 623.7 to 495.6, `[n, 2]` 554.0 to 427.0 and `{x: n}`
  1,145.3 to 1,021.2. A method with arguments and a builtin of two are
  what they were (`a.starts_with("a")` 417.9 and 416.9, `m.has("k")`
  532.8 and 529.8, `m.get("k", 0)` 574.9 and 571.9). Over the compute
  set no program runs more than 1.0016 of what it ran: `sieve` 1.0016
  and `lists` 1.0007 (two instructions a `push`, which keeps its
  window), `regex-ish` 0.946, `strings` 0.959, `json` 0.964, `maps`
  0.969, `trees` 0.972, `csv` 0.973, `strbuild` 0.980, `words` 0.985,
  `json-deep` 0.985, `startup-10` 0.988, `nbody` 0.991, and the programs
  with no such form (`loop`, `mandel`, `fib`, `fannkuch`, `spectral`,
  `closures`) 1.000; the geometric mean of the 25 is 0.988. Tests: every
  refusal by its name, for the whole module and for one function read
  alone; each form by hand on the VM with a register and a constant in
  each place, on the second tier, the general path, through a body's
  host, under a recording and with cells; scripts on both engines at
  every step budget, with errors, callbacks, cells, an argument that
  writes what an earlier one read, 64 and 65 operands, maps of 1, 16,
  17, 32 and 33 keys, and burns with their journals; random modules.

- **A way into machine code is closed on its own failures** (#339, phase 3;
  decision 0008, section 4). The VM stops entering a function's machine
  code at a way in whose guesses fail too often: at each 64th failure it
  looks whether the code counted 16 steps of its own for each one. It kept
  one pair of counts, failures and own steps, for a whole function. So a
  way in that failed at every call stayed open beside a loop of the same
  function that paid, and a loop that paid could lose its way in to a
  neighbor's failures. Each way in has a pair of its own now, and a step is
  counted at the way the code was entered by, wherever it stops. The
  window of 64 and the 16 steps a failure are what they were, and a
  function with one way in is given up at the same failure as before.
  In instructions a call, before and after: a function of two loops,
  warmed from a profile of ints and called with a float, so that the
  ways in ahead of its second loop fail at every call and the second
  loop needs no guess: with a second loop of 21 steps a call 4,127.9 and
  3,754.5 (4,075.4 with no machine code, so it was slower warmed than
  not), and with one of 81 steps 5,458.2 and 4,702.1. A function whose
  machine code has one way in gains nothing and pays the entry. It costs
  7 instructions at each entry into machine code in a compiled program
  and 10 in a warmed script, in one function of the VM, and the fast
  loops are the same machine code but for displacements. `nbody`, which
  enters machine code 20,003 times, runs 1.0002 of what it ran;
  `richards`, `deltablue`, `spectral`, `fannkuch`, `mandel`, `trees`,
  `strings` and `words` run 0.9998 to 1.0000.
  [docs/PROGRAMS.md](docs/PROGRAMS.md) says how a way in is given up.
  Tests: two ways in of one function, one failing and one paying, in
  either order; steps counted at the way entered and not the one the code
  stops at; 63, 64 and 65 failures; a function with one way in held
  against the old rule over random histories; and the marks a run keeps
  name the right place.

- **A script that comes from a pipe runs** (#362). `cat s.cig | cig run
  /dev/stdin`, `cig run <(cat s.cig)` and `cat s.cig | cig check
  /dev/stdin` worked on nothing: `run` printed nothing and ended with 0,
  `check` said `ok: /dev/stdin (0 statements, 0 warnings)`, `chains`
  listed no chain, and `cig run` on a named pipe never returned. cig
  opened the script twice, once to look for its pin and once to run it,
  and a pipe gives its text once, so the second read was of an empty
  script. Every command now opens its script once, and the text the pin
  is read from is the text the command works on. By a pipe on
  `/dev/stdin`, a process substitution or a named pipe a script runs on
  both engines with the output, the exit status, the plan and the journal
  its file has, and `--dry-run`, `check`, `chains` and `light` work on
  that text. For a file it closes a gap: one that was replaced between
  the two reads ran under the pin of the file before it.

  Where a script would have to be read again, a stream is refused with
  the new **`E810`** and what to do (save the script to a file), and
  nothing runs. That is a pin that names another version of cig (before,
  that cig was handed the path, read nothing and reported success), a
  trial against the version the text last went through on when that
  version is in the humidor (`--no-trial` runs it on this cig alone),
  `cig cherry warm` (before, `nothing to warm` and 0) and `cig pin`
  (before, it wrote the pinned text into the pipe and said `pinned:`).
  A stream leaves no first-sighting mark and starts no lowering, as
  before, and its run's record names what it was given by (`/dev/stdin`)
  with the hash of the text that ran. A module kept for that text is
  found by a later run of the same text, from a file or a stream.
  `pass.issue` and `pass.memo` with `code: true` have no script file to
  record in a stream, and say so.

  `stdin()` in a script that was itself standard input (`cig run
  /dev/stdin`, by a pipe or by a redirected file) is an error that says
  why: all of standard input was read as the script. Before, by a
  redirected file on Linux, it returned the script's own text. Tests:
  `tests/stream.rs`, each with a pipe on `/dev/stdin`, a pipe on another
  descriptor and a named pipe whose one writer writes once.

- **An ordinary run finds its warm functions and keeps what it saw** (#339,
  phase 2, the VM's half; decisions 0003 and 0004). A profile came from
  `cig __feedback`, a command nobody runs. Now every `cig run` of a script
  on the VM samples itself, records what is warm, and keeps the result in
  the tin, where `cig cherry warm` already looks.
  - **A sample each 16,381 steps,** taken where the step countdown ends
    anyway: the function on top, and the `steps` instruction it fell at.
    The countdown stops one step short of the sample point, so the
    samples lie a quantum apart and not a quantum and a step. Four
    samples in a run make a function warm.
  - **A warm function is recorded** for 256 steps at its fourth sample
    and at each doubling after it, and at each place that turns warm with
    no recording there yet, so a function that works in phases is seen in
    each. A few steps in a thousand are recorded ones, at the most.
    The first warm function of a run reads the kept profile, once, and a
    function it says is settled is not recorded.
  - **A function is settled when a whole run of it adds nothing** to what
    the file holds: no site and no mark. It is recorded again when a run
    spends its time where no run before it did, when a run goes further
    than any before it, and when a guess made from its record fails.
  - **When the run has ended** it keeps what it found, only where that is
    more than the kept profile held: a site or a wider set, a higher
    bucket of a warm function or of a loop in one, a newly settled
    function, a mark of native code (a closed resume point, a window of
    leaves on a guess, a lost build), and marks only from an entry that
    was built from the kept profile as it stands. A run that ends in an
    error, in `exit` or at its step budget keeps what it found too.
  - **What takes no sample:** the tree-walker, a compiled program, a
    REPL, `cig __feedback`, a dry run, a run with raised rights, a script
    whose module the tin does not keep, and every run with `cig config
    profile off` (or `CIG_PROFILE=off`). A script read from standard
    input keeps no profile, and neither does a run whose tin cannot be
    written.
  - **What it costs,** counted: a run that takes no sample executes 33
    instructions more (the median of 30 paired counts); the fast loops
    are the same machine code but for displacements; one sample costs a
    run 633 to 662 instructions, one in 16,381 steps. In 200 runs of
    cigo's thirteen commands in rotation two wrote, the tenth and the
    eleventh; each compute program with a warm function wrote at its
    first two runs and at none of the eight after. Against the setting
    off, a compute program's second run executed at most 1.0097 times
    the instructions, but for two of the shortest, `loop` at 1.0132 and
    `richards` at 1.0178, which is what their recordings cost, and its
    tenth run at most 1.0018.
  - Tests: a sample every 7 and every 61 steps under every program of
    the VM's differential tests, at every step budget, bare and through
    the driver in every style; a typed entry that runs through a sample
    point; a callback's machine; a function in three phases, a branch
    only some runs take, a guess that failed; step budgets at a sample
    point, a step to each side of it and inside a recording; the kept
    file through five runs of one script, two tins, six runs at once, a
    tin that can only be read, and the runs that leave none.

- **Bytecode in a function with machine code runs as fast as anywhere
  else** (#339, otmof-ops/cig-compile#139). The VM's fast loop counts two
  `steps` in a row as one. A function that has machine code has a table of
  its own, with no instruction where the machine code can be entered, and
  that table still had every `steps` apart. So a loop whose guess fails
  at every turn, once its way in is closed, cost more than the same loop
  in a script with no machine code. The table holds the pairs now, taken
  apart only where the second of the two is such a way in. In
  instructions a turn, with the way in closed, before and after: a loop
  that compares two strings 207.5 and 179.3 (169.6 with no machine code),
  one that joins two lists 1,290.9 and 1,273.2 (1,274.8). Over the 25
  programs compiled with machine code, `strbuild` runs 0.987 of what it
  ran, `words` 0.992, `richards` 0.996, `nbody` 0.999, and none more than
  7,000 instructions over. Test: what the table holds for a way in at the
  first of a pair, at the second, at both and at neither, and after one is
  given up.

- **Three studies behind the choosing of paths** (#339), in
  `docs/research/`. `cost-model.md` (R9): one cost model for the engine,
  the plan and warming, with its error counted over 43 programs and
  commands. `exits-and-demotion.md` (R10): what a failed guess costs and
  when to give one up, from four rules built and counted.
  `learning.md` (R11): what a chooser that learns from its own runs could
  gain over that model (0.33% to 0.34% in the mean over the same 43), and
  how many runs a verdict takes.

- **A release's jobs no longer write to the release at once.** Each build
  rewrote the release's text as it added its asset, and one of eight
  failed on it (v1.12.1, v1.26.0: the job was run again). One job makes
  the release, every build waits for it, and a build only adds its files,
  trying again where GitHub refuses.

- **A profile has a second format, a file it is kept in, and a first
  reader** (#339, phase 2, the half with no VM in it). Ordinary runs of a
  script are to leave behind what they saw of it, so that `cig cherry
  warm` compiles from that without anyone recording a run by hand. This
  is where it is kept and who reads it; the runs that write it are the
  VM's half.
  - **Format 2 of the profile** (`cig_native::profile`). The header is
    128 bytes: format 1's 64, then the hash of what a compiler was handed
    when the profile was last judged, and the compiler its marks are of.
    A function's state is two things: settled (a recording of it added
    nothing) and how many builds of it lost, 0 to 3. A pc holds its site
    as before and, beside it or alone, three new kinds of record: the
    samples that fell at a `steps` instruction, as a bucket; the leaves
    native code took on a guess there, in windows of 64; and a resume
    point the runtime closed. The reader still takes nothing on trust
    and the writer still refuses what the reader would; a profile still
    has one encoding; a merge is still the same either way round, by
    maximum and by union for the new fields. Format 1 is refused by its
    number.
  - **What a compiler is handed** is the profile without its judging and
    its maker's name, so the hash an entry records is of what the
    generator read and of nothing else. The lost builds, the leaves and
    the closed points are one compiler's: a writer drops those of any
    compiler but the one this cig trusts, and a compiler is handed none
    but its own, from a kept profile and from a file `--profile` names
    alike.
  - **The kept profile** is one file a module under `tin/profiles/`,
    named by a hash of the module's own hash, so a cig built again at the
    same version finds it. It ends in a MAC over every byte before it,
    under a key file of its own (`profile.key`). A file that is cut
    short, too long, of another format or module, or under a MAC that
    does not hold is no profile, and the next writer replaces it. With
    raised rights no profile is read or written.
  - **Keeping reads the file again, merges, and writes nothing where the
    result is what the file holds.** A function is written settled only
    by a write that adds no site to the file, so what one of two runs
    writing at once alone had found is found again, and not settled
    without. What was last judged is written by a call of its own, and
    only over the bytes that were judged. A kept profile measured with
    other values is replaced only by a run that found a function.
  - **It is at most 32,768 bytes,** and the writer keeps what fits,
    hottest first: by bucket from the highest, each function that still
    fits. A function whose record alone is longer than half of that
    loses its longest sites first, so the hottest function of a script
    over wide records is kept and settles.
  - **`cig cherry warm` compiles from the kept profile** where there is
    one, and the entry records the hash of what the compiler was handed.
    `--no-profile` compiles from none, `--profile` still names a file,
    and the two together are a usage error. With `--verbose` one line
    says which profile the compiler had. Where none is kept, `warm` does
    and says what it did before.
  - **`cig config profile on|off`**, on by default, and `CIG_PROFILE`,
    which `0`, `false` and `off` turn off. Off, `warm` reads no kept
    profile.
  - **`cig tin` counts the kept profiles, and `cig tin gc` removes one
    whose module is gone once no run has read or written it for 30
    days** (`profiles`, `profiles_bytes`, `profiles_removed` with
    `--json`). So the `gc` that follows a new build of cig, which
    removes every module the build before it kept, leaves the profiles
    for each script's next run. `cig doctor` says when no profile can
    be kept: a profile key or a folder that is not the user's own.
  - `cig __feedback --kept <script>` prints the kept profile of a
    script's module, and runs nothing.
  - Every script warmed from a format 1 profile is warmed again from a
    format 2 one: `cig __feedback --profile` writes format 2, and a
    `cig-cherry` built for format 1 does not read it (`E2382`, which now
    says so). Decisions
    [0004](docs/decisions/0004-warm-functions-and-the-kept-profile.md)
    (sections 4 to 7, 10 and 11) and
    [0008](docs/decisions/0008-exits-for-guesses.md) (section 7) are
    amended with the counts behind each change.

  Tests, each seen failing against a planted fault: every new field and
  kind read back, and refused in each broken form by name and byte; the
  merge over random profiles, in every order, to the same bytes; two
  processes keeping at once, with every read between them a whole
  profile; a leftover of a killed write; a damaged file, another key,
  format 1 and a file one byte too long, each none and each replaced;
  a function settled only over the sites the file held, with two runs
  writing at once; a judging written only over what was judged; the
  bound, what is kept first, a record longer than the bound, and the top
  level of a script over wide records kept and settled; the sweep with a
  profile's module, without it, old and young, and after cig is built
  again; raised rights; and `warm` from a kept profile, from a named
  one, from none by `--no-profile` and by the setting, and with none
  kept, told apart by the compiler's command line, the bytes it took and
  the hash in the entry.

- **A `cig run` costs the same however much its home has run** (#299).
  A start paid for the home's history in four ways: every run since the
  index's marks were written added 22,000 instructions to the next start;
  about one run in sixty rewrote the whole index while its user waited;
  the file that remembered each script's last good run held every script
  and was read whole at every start; and the first start in a home that
  was copied or restored opened every run folder. A script's last good
  run is now one small file found by the script's hash
  (`runs-good/<first two characters>/<script sha256>`), beside a mark
  (`runs-good/mark`) that says how much of the run index those files
  account for and that every append moves. A start reads the mark, holds
  it against one `stat` of the index and one of the runs folder, reads
  the one file, and confirms it in that run's own record, as before.
  Nothing of the index is read. **No run rewrites the index:** the
  rewrite that drops superseded lines happens at the end of a batch of
  removals, in `cig tin gc`, in a full `cig runs` listing and in the
  lowering's child, and without any of them the index holds two lines a
  run kept. **A copied home's first start is an ordinary start:** the
  mark knows a copy by its runs folder being another folder, and is then
  held to what a copy keeps (the index's length and last bytes, the count
  of run folders) and not to inodes and times. **An older cig in the same
  home** (a pin hands a script to one) reads and writes what it did: the
  index's lines are unchanged, and it knows nothing of `runs-good`. Its
  lines are past the mark and are folded in by the next start; an index
  it rewrote has the files made again from the index's text; a run folder
  with no line (cig 1.19 and older, or a folder removed by hand) is found
  by listing the runs folder's names once and opening only what the index
  does not name. A last line a power cut left unfinished is cut away and
  the runs it may have ended are read from their records. Only an index
  that is missing or holds a line that is none of its own is still
  written again from every run folder. A run's folder is made, and a
  pruned run's folder removed, under the index lock with its line, and a
  line is one write, so a start beside a run that is beginning, ending
  or pruning (`keep_runs`) no longer finds a home it has to repair: of
  10,000 starts, eight at a time, beside `keep_runs 5`, 0 read more
  than its own script's file, where 1,754 did before removal went under
  the lock. **After a power cut** the system may have kept the mark and
  lost a script's file written just before it, so a mark is believed in
  full only in the boot it was written in (Linux): behind an older one
  the index's last 64 KiB are read again, by the first start for its
  script (8,446,133 instructions, once) and by the first run for the
  files. **A `runs-good` that cannot be written** (a file in it is
  another user's) is moved aside whole and made again, once; where that
  cannot be done either, starts read the index's text and try no repair,
  and `cig doctor` has a line for it with the remedy.
  **Counted** (user instructions of `cig run --engine vm` of
  `bench/compute/hello.cig`, module kept, static release builds, one
  performance core): over 200 runs one after another from an empty home
  the least is 1,267,758 and the greatest 1,270,211 (1.002 of it), where
  they were 1,287,668 and 10,265,276; a start at 1, 100 and 10,000
  runs kept is 1,267,094, 1,266,968 and 1,267,555; at 1, 1,000 and
  10,000 scripts run it is 1,268,851, 1,268,642 and 1,269,054, where
  it was 1,287,118, 4,335,333 and 32,946,055; the first start after
  `cp -r` of a home of 10,000 runs is 1,282,861, where it was
  489,310,451; the start after a run killed in its script is
  1,267,548, where it was 1,434,509. Every case is within 1.2% of a
  start in a home of one run. **What it costs:** one file of 4 KiB a
  script that has a good run kept; an index that runs alone no longer
  compact (12.3 MB at 10,000 runs, 6.5 MB once rewritten); and, after
  a power cut, the cases `docs/BURN.md` names in which a script's last
  good run can read as the one before. Nothing under `runs-good` is
  ever flushed: a run that burns nothing still flushes nothing, and a
  run that burned flushes what it did. `runs-good` is a cache of the
  index: removing the whole folder is safe. This
  takes the place of the marks 1.26.0 keeps (#252: `runs-index.good`,
  `runs-index.boxed`); a rewrite of the index removes them, and a 1.26.0
  that is handed a script in the same home makes its own again. What
  `cig runs`, `unburn`, the trial and `cig tin gc` say is unchanged. Tests: the lookup names
  the run a read of every run folder names, over three random histories
  of two hundred steps with older cigs' lines, pruned runs and folders
  changed by hand, and the two are counted to be two ways; runs that end
  at once, in one process and in eight; a line cut short, a script file,
  a mark and an index line that do not read; a copied home; the lines
  and the record the released 1.25.0 writes; a mark from before this
  boot beside a script's file a power cut lost; a store that cannot be
  written, once and then again; a start beside a removal; a pipe and a
  link in a file's place; and, by a trace of its system calls, a run
  late in a home's history making the calls an early one made, in the
  order that keeps a stopped process harmless; and a home with no index
  and runs whose records do not read, which a start leaves to the next
  listing and opens no journal for. Each was seen failing
  against a fault of its own.

- **A builtin that calls back does it on one machine** (#339, #243).
  `xs.map(f)`, `filter`, `reduce`, `each`, `any`, `all`, `find` and
  `sort_by` made a machine of the VM for every element and gave it back
  after it: about 1,000 instructions around a function that may take 100,
  so `xs.map(f)` was no cheaper than the loop it replaces. The builtin
  now makes one at the first element and gives it back when it is done or
  raises. Each call is what it was: the function starts with its
  registers past the arguments null and without a cell, the depth is
  counted (`E506`), an error leaves the interpreter's counts as they
  were, and an empty list still calls nothing and raises nothing. An
  element of `xs.map(f)` with `f` adding one: 1,389 instructions to 772;
  `lists` runs 0.744 of what it ran. Tests: every one of the eight over
  lists of 0, 1, 3 and 20 elements, builtins called back, closures that
  capture and write, callbacks inside callbacks, errors in the middle of
  a list caught and the same calls made again, and the depth's limit
  from inside a callback, each on both engines at every step budget; and
  how many calls were made on a machine of the builtin's, counted.

- **Everyday forms stay on the VM's fast path** (#243). What the fast
  loop did not run went the general way at five to ten times the cost.
  In instructions a turn of a loop, the loop's own taken off:

  | form | before | after |
  |---|---:|---:|
  | `xs[-1]` | 1,055 | 168 |
  | `m.get("k", 0)` | 973 | 574 |
  | `m.has("k")` | 925 | 532 |
  | `s[0]` | 841 | 273 |
  | `s + "x"` | 830 | 349 |
  | `m.len()` | 579 | 389 |
  | `-n` | 435 | 100 |
  | `m[key] = n` | 426 | 224 |
  | `m[key]` | 358 | 142 |

  - **A negative literal is a constant.** `-1` was the constant 1 and an
    instruction that negated it at every turn. `-` of the least integer
    is still its own `E503`.
  - **The loop's second tier runs** `-x`, an index from the end of a list
    (read and written), an index into a string, and string `+` with a
    constant beside string `+` of two variables. An index into a string
    walks it only as far as the character, and past an end raises what
    it raised.
  - **A map of up to eight keys is looked through,** not asked by a hash:
    a method call on a map hashed two names, at about 230 instructions
    each.

  Over the 25 compute programs, with the entry above: 0.961 in the
  mean; `strbuild` 0.603, `lists` 0.744, `dispatch` 0.867, `csv` 0.963;
  `maps` and `words`, which do nothing but look up in large maps, 1.006.
  The lowering's version goes to 4. Tests: each form against the general
  path, with the case it leaves to it, and which of the two ran; a key in
  a map of 0 to 17 keys against its hash.

- **A program with native code pays less to switch frames.** After a call
  or a return the loop asked whether the function on top has a body,
  whether its registers carry cells, and whether a body waits on the
  frame, 15 instructions a frame: `trees` and `spectral` ran 1.7% and
  1.2% more instructions with native code than on their bytecode. The
  function says the first two in one byte, and only a return is asked the
  third: 1.0% and 0.6%. Over 17 compute programs with native code, with
  the two entries above: 0.971 in the mean.

- **A running script goes into a recording in the middle of its run and
  comes out again** (#339, phase 2; decision 0003, amended). The recorder
  could only start with the run: a recording asked for later was never
  found outside a test build, and a run recorded from its first
  instruction ran whole on the machine with bodies. Now:
  - **The step countdown stops at a point as well as at the budget's
    end.** While a recording is open or asked for the point is held, so
    the next `steps` of any machine leaves the fast loop and finds the
    recording. A run that records nothing executes the instructions it
    executed before.
  - **The machine a run is on carries its recordings.** One without
    bodies lends its frames to the one recording loop and has them back
    when the recording ends; the driver of one with bodies carries where
    no native code is under it, and a recording asked for under a body
    waits for it or is spent after its steps. No run starts on another
    machine for a recording's sake.
  - **A function a builtin calls back is recorded:** its machine joins
    the open recording at its first `steps`, and the machine that called
    the builtin goes on with it afterwards. A lambda that is one
    expression counts no step and is still not recorded.
  - **A recording in a script with native code is of its bytecode** for
    its steps: the loop enters no body and calls no typed entry.
  - **A recording lasts 256 steps** (it was 1,024; `cig __feedback` with
    no number still records the whole run), and a function may be
    recorded more than once in a run.

  `cig __feedback` prints one more thing than it did: the record of a
  named function handed to `map`, `filter` or a sort.

- **A call of a pull that needs no closure names it in the instruction**
  (#339, research R1 step A; #243). A `call` reads a function value from
  `R(A)`, tests that it is a compiled function of this program, counts
  its arguments, and pushes and pops its upvalue list; a pull that calls
  itself captured its own slot to have that value. The lowering knew the
  callee all along. Now:
  - **`callf A, B, K`** calls the function its table's entry names. Each
    function has a table of the functions it calls so (`callees`, beside
    its constants), and `K` is an entry of it: one word serves a module
    of any size, where an index in the instruction has 8 bits and cigo
    has 1,038 functions. `R(A)` takes the result and is never read.
  - **The verifier holds the call at load**: the entry is there, the
    function it names is a pull with no upvalues, and `B` is its arity
    (`callee-out-of-range`, `callee-not-a-pull`, `callee-has-upvalues`,
    `callee-arity-mismatch`). Every entry of the table is a function of
    the module, whether a `callf` names it or not (`callee-not-in-module`).
    So the VM asks four things at the call: the callee is loaded, it has
    no native entry, the stack holds its registers, and the depth has
    room (`E506`, the error and the position a `call` gives).
  - **Which calls**: those of a pull that captures nothing once such
    calls are taken out, given its own number of arguments. That is the
    largest set of pulls each of whose captures is a slot of a pull in
    the set that it only calls: a pull that calls itself is in it, and
    two that only call each other both are. A pull that reads a variable
    of another function is not, nor is one that calls such a pull or uses
    a pull as a value. A call with the wrong count stays a `call` and
    raises `E401` when it is reached, as before.
  - **Those pulls and what stands between them capture less**: a pull
    that names itself has no upvalue and its slot no cell, and a lambda
    between a call and the pull it calls no longer hands the slot down.
    Every pull keeps its closure and its declaration, so a pull used as
    a value, and `--light`, read what they read.
  - **A recording** holds a `callf`'s callee as it holds a `call`'s, so a
    profile names the function the same way.
  - **What the fast loop stops at is one word** in the loop's own table:
    `call`, `callf`, `ret`, `tailcall` and an instruction that names a
    captured register, whose operands the loop never reads. Native code
    asks whether the loop stops at every instruction it hands over, and
    the answer is one compare where it was a range and a mask. Programs
    with native code, against the runtime before this change: `nbody`
    0.9986, `richards` 0.9969, `strings` 0.9972, `regex-ish` 0.9972, none
    over 1.0003.

  The bytecode's format goes to 3 (the table, and a directory entry of
  84 bytes); a module of format 2 is refused as one of format 1 is. The
  lowering's version goes to 3, so what an earlier cig kept of a script
  is lowered again. Measured in counted instructions against a build of
  the same main: a call and its return 568 to 490 for no argument, 584
  to 505 for one, 635 to 556 for two and 737 to 658 for four, and 774.5
  to 643.5 in `fib` with its body; a call through a value is what it was
  (577, and 540 for a lambda). Over the compute set `fib` runs 0.832 of
  what it ran, `trees` 0.883, `spectral` 0.942, `closures` 0.968 and
  `json-deep` 0.972; the loops with no call (`loop`, `mandel`,
  `fannkuch`, `sieve`) 1.000; no program is over 1.0004, and the
  geometric mean of the 25 is 0.983. Tests: the verifier refuses each
  rule by its name, for the whole module and for one function read
  alone; the set, script by script (a pull that names itself, a ring, a
  pull that captures data and the ones that call it, a pull used as a
  value, a wrong count, a call from a lambda, from a loop's closure and
  from three levels down); each of those on both engines at every step
  budget, with errors raised in a callee, caught in a caller and at the
  depth's limit; by hand in the VM, the call beside the fast loop and on
  the general path (a callee not loaded, a stack to grow, a caller with
  cells, a two-word `callf`); random modules that call by index, the
  same on the machine with no body and in every style of body; and a
  profile's site.
- **The studies behind cig-cherry are public** (#279;
  `docs/research/cherry/`). Eight studies of what a just-in-time compiler has to
  decide that an ahead-of-time compiler does not: when to compile, collecting
  feedback, entering a running loop, exits, caches and signing, what the system
  allows, the roads not taken, and what to write in place. Each cites its
  systems by file at a pinned commit, and the README says what cig measured
  first, which papers were read, and what became of every recommendation.
- **A script isn't compiled anew for what seldom comes** (#388; decision 0008, amended). Where
  native code went back to the bytecode 64 times in a run at one place, the profile said so,
  and the next build asked there in every turn. Now it takes one in ten thousand of the run's
  steps as well.
- **`cig cherry why` says which values a function's native code is for** (#388): for the kinds
  that its runs met, at so many places, or for any kind, since it has lost before. A `cig-cherry`
  that doesn't tell says nothing of it.

## 1.26.0 — 2026-12-23

`cig run` runs on the bytecode VM by default, and a script's hot loops and
typed functions can run as native code. Over the 25 programs of
`bench/compute`, a script that has been run before executes 0.46 of the
machine instructions it did on 1.25.0 and takes 0.47 of the time, and each of
the 25 is faster (one laptop, each release's own default engine, medians of 21
runs; a second copy of this build agreed within 2% on every program longer than
5 ms).

No script has to change for it.
[docs/COMPATIBILITY.md](docs/COMPATIBILITY.md) says for the first time what a
1.x release may change about a script that ran on the one before, and every
release from this one on is held to it before it is published: 211 scripts,
each as a dry run, for real, and three times in one tin, 1,055 runs, do the
same on 1.25.0 and on this cig.

**The VM is the default engine** (#259, #254). A script's first two runs take
the tree-walker, the second leaves a process behind that lowers the script, and
every later run starts from the kept module. `--engine tree` and `cig config
engine tree` are there as before.

**`cig cherry warm script.cig`** (#279) compiles what the script spends its
time in, once, and keeps it signed in the tin; every later run loads it. It
needs `cig-cherry`, the compiler
[cig-compile](https://github.com/otmof-ops/cig-compile) builds. A run uses only
what the compiler this machine trusts has made (#338).

**Six methods do a loop in one call:** `list.count`, `list.counts`,
`list.extend`, `list.repeat`, `map.inc` and `string.count`.

**A variable a function captures no longer slows its loops** (#335). A turn of
a loop beside a closure took seven times the instructions of any other; it
takes the same.

**`cig pin` and `cig check` know every method,** every option of a hop, and
everything that arrived since 1.22.0 (#352), so a pin names a release the
script runs on.

### Added

- **Native code is used only where the compiler that made it is the one
  this machine trusts** (#338). `cig cherry warm` keeps a script's native
  code, signed, and a later run loads it. What an entry said of the
  compiler that made it was that compiler's version text, which the run
  did not look at, and which would not have helped: the fix of a wrong
  body in the code generator (otmof-ops/cig-compile#141) changed no
  version, so code the faulty compiler had made would have gone on
  running after the compiler was replaced. Now:
  - **An entry names its compiler by a hash of the compiler's own bytes**
    and of its answer to `--versions`, under the entry's signature.
    `warm` hashes the `cig-cherry` it starts, and records it as the one
    this cig trusts.
  - **A run uses no entry another compiler made,** and none while a file
    lies where the trusted compiler was that `warm` has not seen: one of
    another length, modified time or changed time. So replacing
    `cig-cherry` is enough: nothing the old one made is run again. It
    costs a warmed run one `stat`, with no difference in the instructions
    counted, and a script that was never warmed nothing.
  - **The next `warm`, of any script, settles it.** The same bytes under
    another time are trusted again, with every entry they made. Another
    compiler is trusted instead, and one line on standard error says how
    many other scripts are to be warmed again; until then they run on the
    VM.
  - **Where the compiler was taken away, what it made stays in use,**
    unless a `cig-cherry` is found where `warm` looks for one: that one
    was put in another place, and no `warm` has accepted it. A home
    copied together with its compiler is warmed once where it lands,
    since a copy has a changed time of its own.
  - A compiler that is replaced while `warm` runs it is `E2382`, and
    nothing is kept. A `warm` that fails after it accepted another
    compiler says so, and that the script runs on the VM until it is
    warmed. `cig tin gc` removes the entries of a compiler that is not
    trusted.
  - The entry's format goes from 2 to 3, so every script warmed before
    this is warmed again. Decision
    [0007](docs/decisions/0007-the-native-cache-in-the-tin.md) has it as
    its point 12.

  Tests, each seen failing against a planted fault: an entry of another
  compiler that says the same of itself is not run; a compiler of the
  same length under the same modified time is another; each part of the
  mark is held alone; a compiler replaced and not yet used holds its
  entries back until a `warm`, one that cannot be asked about does too,
  one that is gone leaves them in use unless another is found, and the
  same bytes under another time are trusted again by one `warm` of any
  script; a run asks once about the compiler; an entry of format 2 is
  refused by its number; the key is read whatever follows it in its
  file; a `warm` overtaken by another says so.

- **What 1.x may change about a script that ran yesterday is written
  down, and a release is held to it** (#348). `docs/COMPATIBILITY.md` is
  the promise for a script that is not pinned: within 1.x it runs on
  every later release with the same output and exit status, the same
  burns in the same order with the same plan, a journal that means the
  same (a run made by 1.25.0 was put back by this build, and the other
  way round), and the same error codes at the same place. It says what
  that does not cover (time, memory, the wording of a message, a run's
  id, the engine, `cig __` commands, `CIG_INTERNAL_*` variables, the
  tin's own files), what a release may change and under which heading of
  its notes, the ways out (the pin, the humidor, the trial), and, as a
  proposal, what would justify a 2.0. Three things are written as they
  are and not as they were assumed: a caught error gives a script its
  `message`, `kind` and `line` and no code, so a script that prints
  `err.message` follows the wording; a run journaled by an older cig is
  put back by the installed one, and only a journal of a newer format
  goes to the cig that wrote it; and `cig pin` knows no method and
  nothing newer than 1.22.0, so the pin it writes can be too low. **The
  test:** `tests/release_corpus.rs` runs 159 scripts (every `.cig` of
  the repository and the 47 burn programs) on another cig, named by
  `CIG_CORPUS_AGAINST`, and on this build: as a dry run, as a real run,
  and three times in one tin, where the default engine reaches the VM.
  The runs are compared by what `tests/engines.rs` compares its engines
  with, now a module both use (`tests/corpus_run`): exit status,
  standard output, standard error, the files left, the record and the
  journal line for line. A diagnostic is held by its code, its kind and
  its position, and its wording is left out; a script that calls
  something the other cig's library does not have is named, and compared
  only up to where the other cig stopped. Any other difference fails
  unless `tests/release_corpus.toml` has a row that names the change and
  the heading of the release notes it is under, and a row that matches
  nothing fails once its release is the one compared with.
  `CIG_CORPUS_EXTRA` adds a folder of scripts, yours for one. **Against
  1.25.0:** 795 runs, no difference, no row; ten scripts need the six
  methods of this release. **The release:** `release.yml` has a job
  `corpus` that fetches the release before the tag, checks its Linux
  asset against its sha256, and runs the test on a release build; no job
  publishes unless it passes, and a dry run runs it against the newest
  release. The CHANGELOG's introduction lists the headings a released
  section sorts its entries under from 1.26.0 on, and `CONTRIBUTING.md`
  has the release checklist. Tests: a changed code, line, output, file,
  order of burns and journal line are each seen in the part they belong
  to, and a reworded message is not; a difference needs its row and a
  row its difference; the allow list reads, and says what is wrong with
  one that does not; a script that needs a newer cig is known by the
  code and the name, and by nothing a message says; every script of the
  repository is in the corpus; a released section uses the listed
  headings and no other. Each was seen failing against a fault of its
  own, 31 in all, and the comparison of the whole corpus against a
  stand-in release that prints one line more.

- **`E1011`: native code this target or this runtime does not run**
  (#339). The registry has cigcompile's new refusal: `cigcompile build
  --stage c` is to be a program with native code or an error, and no
  longer a stage `b` program with a note. `cig explain E1011` says which
  targets and which cigs run it and what to type instead.

- **A warmed script gets its typed entries** (#279). `cig cherry warm`
  now keeps a script's typed functions as well as its loops: functions
  compiled whole for a row of argument types, which the VM calls with
  their arguments unboxed and which call one another directly. It is
  the code that makes a program like `fib` fast when compiled, and a
  warmed script had none of it.
  - **`fib` warmed executes 0.071 of its cold run's instructions**
    (13.4 million for 189.5 million), and 1.007 of its compiled program's on
    the same runtime. A turn of a bytecode loop that calls a typed
    function goes from 5,620 instructions to 2,776.
  - **The hand-off.** `warm` sends the script's text to `cig-cherry
    entries` (otmof-ops/cig-compile#128), which lowers it as `cig run`
    does and answers with the section a compiled program would carry.
    `warm` takes it only when its footer names the module cig itself
    keeps for the script, and holds every typed entry to a function of
    that module with its count of parameters, and every site to a place
    in the script's text. A compiler that does not know the question, a
    script it does not take, or an answer for another module falls back
    to the loops of the kept module, as before; `--verbose` says which.
    A defect of the compiler is `E2382`, and so is an answer to the
    fallback's question that holds typed entries.
  - **In the tin.** Typed entries call one another, so their code is
    one unit: the start of the section's code, with a row of its own,
    its extent and its MAC. The format's number does not change: an
    entry made before this stays good, and a cig from before meets an
    entry with a unit as a miss.
  - **In a run.** The unit is read, checked against its MAC, sealed
    and mapped the first time a call finds a typed entry for the types
    of its arguments, and not before; that test comes before the call
    is counted. A unit that does not pass is not used: its functions
    run their bytecode, the loops keep their native code, and the run
    says nothing.
  - **A warmed script runs on a compile of the VM of its own,** and the
    two a compiled program runs on gained nothing a compiled program
    executes: for a turn inside native code, through a typed entry,
    through a body's entry, in bytecode, and on a call that finds no
    typed entry, the VM's functions execute the same instructions as
    before, function for function (single-step traces at 10 and 11
    turns). On its own machine a warmed script also enters a
    function's native code in line: 220 instructions where it
    took 233.
  - **A warmed run holds no descriptor of its entry.** It kept the
    entry's file open for the run's life, one descriptor more than the
    same run with no entry: at a limit of five descriptors a run
    succeeded unwarmed and failed warmed. An entry's file is now opened
    for each read and closed, and what is read is held to the MAC of
    the row the run checked at its start. An entry replaced or swept
    while a script runs no longer serves the functions not yet entered:
    they run their bytecode.
  - **Limits.** A typed function called from inside a builtin's
    callback runs its bytecode (a loop entered from one runs natively,
    as before). `warm` lowers the script a second time, in the
    compiler.
  - **Held by** the cache's and the loader's tests with an entry made
    by hand for both machines (one that returns, one that leaves at a
    site); tests that run a child `cig` under `strace` and under a
    descriptor limit; two independent reviews, one of them with
    mutants; and cig-compile's differential suite run against this
    change with every script warmed: 4,381 rows, none different,
    192 scripts warmed, 190 loaded, 75 ran native steps in
    a loop, 143 ran a typed entry.

- **`cig cherry warm` hands the compiler a profile you name, and the
  entry records which** (#279). `cig cherry warm --profile PROFILE
  <script>` reads FILE, a profile `cig __feedback --profile` wrote from
  a run of the script, and hands its bytes to `cig-cherry` after the
  script's text or its module, with their count on the command line
  (`--profile <N>`: the last N bytes of standard input are the profile).
  The compiler guesses types from it, each guess under a test. With no
  `--profile`, `warm` asks what it asked and hands over what it handed
  over, byte for byte. `warm` still runs no line of the script.
  - **A profile has to be the script's own.** The file is read whole, 64
    MiB at the most (the bound `warm` already puts on a script's text
    and on the compiler's answer), read by the profile's own reader, and
    held to the hash of the module the entry is kept for. A file that
    cannot be read, is no profile, or is a profile of another module
    stops `warm` with the file's name and the reason (`E800`, exit
    status 3), before any compiler is started. No native code is kept,
    and an entry from an earlier `warm` stays as it was. Any change to
    a script's text makes another module, so its profile is written
    again after one.
  - **A `cig-cherry` from before the option is told apart.** It refuses
    the command line (exit status 2), and `warm` says that the compiler
    it started takes no profile, by its path, and not that it failed on
    the script (`E2382`). The same compiler still warms the script
    without `--profile`.
  - **The entry says which profile it was built from.** Its header gains
    the BLAKE3 of the profile's bytes as they were handed over, 32 zeros
    for none, under the header's MAC (decision 0007, point 2; decision
    0008, section 8). No run compares it with anything.
  - **That is a new format of the entry, 2, and every warmed script is
    warmed again.** An entry of format 1 is met as an entry of another
    cig is: it is not used, the run says nothing and goes on with the
    bytecode, `cig tin gc` removes it, and the next `cig cherry warm`
    replaces it.
  - **What a profile gains a script is not measured here.** That waits
    for the compiler that takes the option (cig-compile's decision
    0010), and is measured on the 25 compute programs with it.

- **`cig cherry warm script.cig`: a script's planned loops as native
  code, compiled once and loaded by every later run** (#279, #256).
  The command keeps the script's module in the tin as a second run
  would, hands it to the compiler (`cig-cherry`, an executable of
  cig-compile: `cig` links no code generator), checks the section that
  comes back, signs it into the tin's native cache, and loads the entry
  once as a run would before it says `warmed <script>: <n> functions,
  <bytes> bytes of native code`. Every later `cig run` of the script
  finds the entry and runs those loops as native code on the VM's own
  frame: the code a stage `c` program runs
  ([decision 0007](docs/decisions/0007-the-native-cache-in-the-tin.md)).
  - **Nothing a script can observe changes.** A warmed run and the same
    run with no entry are held equal in what they print, write, burn
    and record, and in where a step budget stops them. An entry that is
    missing, damaged, another cig's or another machine's is a miss with
    nothing said, and the run is the VM's as before.
  - **What is kept is signed.** One file a module in `tin/native/`,
    with a MAC for each function's code and one for everything else,
    keyed BLAKE3 under `native.key` in the keys directory (never the
    tin's master key, never the module cache's). The compiler holds no
    key and writes nothing in the tin.
  - **What is run cannot change.** A run checks every byte it uses,
    copies the code into a memory file, seals that file against
    writing, growing, shrinking and unsealing, and maps the sealed copy
    read and execute. The tin's own file is never mapped. The new
    `unsafe` (the memory file and its seals) is in `cig-native`'s
    loader.
  - **A script that was never warmed pays one `stat`** and makes
    nothing. `CIG_NATIVE=0` runs a warmed script on its bytecode.
  - **With raised rights** (setuid, setgid, file capabilities) a run
    looks for no entry at all, and `warm` starts no compiler and keeps
    no native code.
  - **`warm` runs no line of the script** and burns nothing. Where the
    plan gives no loop native code it says `nothing to warm in
    <script>: <why>`, installs nothing and removes an earlier entry.
    `--verbose` adds the compiler's report.
  - **The compiler is asked what it was built for first**
    (`cig-cherry --versions`), and one built for another cig is refused
    before anything is compiled. It is started with an empty
    environment, given the module on standard input and nothing else,
    10 seconds to answer and 60 to compile, and is killed past either.
  - **Three codes, in a new range `E2380` to `E2399`** (`cherry`,
    rendered `runtime`), raised by this command and never by a run:
    `E2381` the system does not let cig run generated code, `E2382` the
    compiler failed on this script (the message names the executable
    that was started), `E2384` the compiler was built for another cig.
    With no compiler installed the command says where it looked and
    exits 127. Nothing the compiler prints reaches the terminal with a
    control character in it.
  - **`cig tin`** counts the native cache's entries and their bytes
    (`native`, `native_bytes` with `--json`), and `cig tin gc` removes
    an entry whose module is no longer kept, that another cig made, or
    that no run has loaded for about 30 days.
  - **A script pinned to another cig is left alone:** that cig runs it,
    so `warm` says `nothing to warm` with the pinned version.
  - **This first version** compiles what stage `c`'s plan picks, with
    no profile and no guesses. Linux on
    x86-64 and aarch64; elsewhere the command says cherry is not on
    this system and exits 0.

- **Six bulk built-ins: the loops scripts still write, done once in
  Rust.** The paper of 2026-11-15 showed where cig gets its speed:
  the built-ins written in Rust (`join`, `split`, `replace`, `find`,
  `sort`), not the loops around them. These add the few that common
  scripts and cigo's `orchestrate.cig` still write as loops, each a
  whole loop done once:
  - `xs.repeat(n)` on a list: a new list of `n` copies of `xs` end
    to end (`[true].repeat(n + 1)`), one allocation of the right
    size; a negative `n` is the message a string's `repeat` gives,
    the value ceiling (E514) stops a request too big to build, and
    the copies share what the elements share (a nested list is one
    list in every copy, as it is after `xs + xs`);
  - `xs.counts()` on a list: a map from each value to how many
    times it appears, in first-seen order; an element is a key as
    it would be for any map (a string, or an int as its digits, so
    `"1"` and `1` are one key), and one that cannot be a key is the
    existing type error for a map key;
  - `m.inc(key)` and `m.inc(key, by)`: add 1 (or `by`) to an
    entry, creating it at 0 first, in one lookup; the new value is
    returned; the key is a string, as it is for `get` and `set`; an
    entry that is not a number is a type error and stays as it was,
    and an int that would overflow is the error `+` gives (E503);
    `by` may be an int or a float;
  - `xs.count(x)` on a list: how many elements equal `x`, by cig's
    own equality;
  - `s.count(sub)` on a string: how many times `sub` occurs
    without overlap; an empty `sub` is 0;
  - `xs.extend(ys)`: append every element of `ys` in place, sized
    once; `xs.extend(xs)` works (the elements to append are
    snapshotted first); the receiver is returned, as `push` does.

  All six are pure, so they may be called anywhere a burn is not
  needed, and they behave identically on both engines (the same Rust
  code serves the tree-walker and the VM). The benchmark programs
  are not rewritten to use them; instead `bench/micro/` has a pair
  of programs (loop and built-in) for each, `bench/ref/idiom/` has
  cig versions of `sieve` and `words` using them beside Python's and
  JavaScript's idiomatic ones, and `bench/micro-builtins.sh` runs
  the pairs. (#255)

- **`cig run --engine auto`, the new default: the VM when a module is
  kept, the tree-walker otherwise, and the lowering for the next run
  left to a child process.** `cig run` picks `auto` when no `--engine`,
  no `CIG_ENGINE` and no `cig config engine` names another. On a first
  run of a script the tree-walker runs it now, paying nothing for the
  lowering, and a hidden `cig __lower <script>` child is left behind to
  lower the script and keep the module under the same `modcache` key
  `--engine vm` would have used. The next `cig run` finds the module
  and starts on the VM. One lowering at a time per script: a marker
  beside the modules, taken with `create_new` and stale after ten
  minutes, keeps twenty first runs that start together from starting
  twenty lowerings; `cig tin gc` removes stale markers and old
  leftovers. A script the lowering refuses is remembered: the reason
  is kept under the same key, so a later run on `auto` picks the
  tree-walker without starting another lowering (the record's
  `engine.why` carries the reason). A new `auto_lower` config key (and
  `CIG_AUTO_LOWER`) turns the child off (`off`: nothing is spawned, no
  module appears) or asks the run to wait for the lowering (`wait`:
  run `cig __lower` as a child and wait for its status, so no test
  sleeps on a background process). `cig run --timings` now splits
  `compile` into each stage of the lowering: `compile-cir`,
  `compile-passes`, `compile-bytecode`, `compile-verify`,
  `compile-load`, `compile-keep`; a run from a kept module prints
  `module`, then `compile-load`. `--engine vm` and `--engine tree`
  mean what they meant; `--no-check` still runs the tree-walker,
  before the cache is read at all; a compiled program is untouched.
  The engine the run picked is recorded as before. The decision and
  what was weighed are in `docs/decisions/0002-cig-run-on-the-vm.md`.
  (#259, #254)

### Performance

- **A closure copies what nobody writes after it, and a function with a
  cell runs in the fast loop** (#335). The register of a
  captured variable carried a cell, and one such register sent every
  instruction of its function down the VM's general path, at about four
  to ten times the fast loop's price. Now:
  - **A captured variable has a cell only when something can write it
    after a closure took it**: a statement after the closure in its
    block or its loop, the closure itself, another function. Any other
    is copied into the closure, and lies in a register like every
    variable. No script can tell the two apart.
  - **A `pull` is made where the last name it reads is declared**, and
    after the pulls it names, so that what it captures has its value and
    is copied too. Nothing could name it earlier: a script that tries is
    left to the tree-walker, as before. Of the 149 functions with a cell
    in 63 scripts (the compute set, the tests' and the family's tools)
    27 are left, and of cigo's 88 there are 12; most of the rest are
    pulls that name themselves.
  - **The fast loop runs a function that has a cell too.** It stops at
    the instructions that name a register with one, and the general path
    runs those. Which ones is read once, at load, from the verifier's
    own list of the registers an instruction may touch.
  - **So does a function that has native code besides.** Between two
    resume points of its body, in the body's `run`, and for the one
    instruction it asks `quick` for, the loop and the fast path run
    whatever names no register with a cell, where all of it went down
    the general path.
  - **A field read or written on the general path keeps the map's shape
    at its site**, as the fast loop does, so native code in such a
    function finds it there at the next turn instead of asking the
    runtime at every one.

  Measured in counted instructions against a build of the same main: a
  turn of a loop in a function with a closure 601.7 to 84.7, where the
  same loop in a function with none costs 84.5; a turn that reads two
  fields there 1,999 to 357; a turn of a top-level loop that calls a
  `pull` which reads a top-level name 2,382 to 976. Over the compute set
  `closures` runs 0.841 of what it ran, the other 24 programs 0.981 to
  1.000, and the geometric mean is 0.992. The lowering's version goes to
  2, so what an earlier cig kept of a script is lowered again. A closure
  is made of the blocks it was (#302): the copy it takes lies in a cell
  of its own. Tests: random code over registers of which any may carry a
  cell runs the same four ways (the fast loop with its stops, the
  general path alone, the same code with no cell, a native body that
  takes turns with the loop at a few points and one at every point), every
  operand and every window of every instruction the loop runs having
  named a cell; random modules with cells run the same with the loop and
  without it; the register list against the verifier's rules on reads;
  which slots are shared, script by script; the order pulls are made in;
  and a script of every kind of capture on both engines.

- **A map literal keeps its shape in a long script** (#336). Two things
  took a literal's shape away once a script grew, and cigo met both. A
  shape took at most 64 children, and the shape of the empty map gets a
  child for the first key of every different literal a script writes:
  from the 65th on, a literal that began with a new key had no shape.
  And a literal's key was known by the `loadk` in the word before its
  `insertmap`, which is two words where the key's register is past 255:
  in a function with more than about 250 registers, as the top level of
  a long script is, every literal's key was taken for a computed one and
  made no shape. A field read of such a map can neither use its site's
  cell nor be read inline. Now a shape's children are walked, by the
  code that walked them, while there are at most 16, and kept in a table
  by key past that, so finding one costs a hash however many there are;
  a shape takes 1,024; the two-word `loadk` is read where the one-word
  test has said no; and a key added by name is looked up in its map
  once, not twice. A run still makes at most 65,536 shapes, and only a
  key the script writes makes one. Measured a turn of a loop, after 64
  or 225 literals of different first keys: a three-key record built and
  one field of it read, 1,043 instructions fewer (4,798 to 3,755); an
  empty map's first computed key, 654 fewer of 2,708. Where a shape has
  at most 16 children nothing costs more than it did: that key 0 to 15
  fewer, a literal's key 7 fewer, a key added by name 27 to 30 fewer.
  Three things cost more. In a shape with more than 16 children, a key
  that is found among the first few costs more than the walk that found
  it at once did: the first child 117 instructions more (58 where a
  literal adds it by name), less for each child after it, and nothing
  from about the fifth where the keys are of one length or the eleventh
  where they are not; a key that is not there costs 44 to 842 fewer,
  and the ninth child 174 fewer. A literal's computed key (`{[k]: v}`)
  costs 44 more on the fast path and 24 on the general one. And a long
  script pays for its top level's shapes when it starts: cold, twelve of
  cigo's thirteen commands execute 168,565 to 384,664 instructions more
  (`--version` 68,925,596 to 69,212,451, 0.42%; its top level's 4,517
  literal keys now walk the tree and make 798 shapes and one table, and
  the peak memory of `--version` is 152 kB higher), and the 200-command
  hook 1,205,279 fewer of 4.15e9. On those thirteen commands, 7 of the
  34 field records of a receiver with no shape now see one (34 to 27 of
  89). With a body for every function cigo's 48,462 failed guesses are
  what they were: every failing field read is in a function that
  carries a captured local, where no site learns its cell yet, but
  14,025 of the 15,139 that read a map with no shape now read one with
  a shape. The 25 compute programs execute 0.9999 of what they did in
  sum; of those that move, `json` is 0.16% lighter (561,253
  instructions), `closures` 0.10% heavier (298,363) and `strbuild` 0.15%
  heavier (17,845), and neither of those two writes a two-word key.

- **Four studies of the losses every path shares: the call, the closure,
  the value and allocation** (#339, research R1, R2, R5 and R6). Each
  says what cig does, with counts taken on `97ad202`; what Lua, CPython,
  QuickJS-ng, Wren, Koka and Lean do, and whether cig takes it; and the
  design that follows, with its order. A call and its return are 568 to
  737 instructions, nearly half of them the fast loop left and entered
  again, and moving the frame switch nearer the loop was counted twice
  and rejected. `richards` and `deltablue` make no call at all, and
  `trees` is a call benchmark: making and freeing its lists is 7% to 8%
  of a node. The pages are `docs/research/calls.md`, `closures.md`,
  `values.md` and `allocation.md`; their rows, the small programs and
  the script that makes every figure are in `docs/research/data/calls/`.

- **Research: start-up, the one-off rule and the kept profile** (#339, R7:
  `docs/research/kept-profile.md`, with its rows). What cig may ask of an
  ordinary run so that it can later compile a script by itself, counted on a
  prototype: 76 of 79 everyday scripts would never take a sample, and for them
  the whole of it is 33 to 77 instructions; a benchmark program writes what it
  learned once; cigo's commands stop writing at the eleventh run of 200. It
  finds that the kept profile has to be named by the module's hash and read
  when a function turns warm, where decision 0004 says the module cache's key
  and the first sample.

- **Why the released runtime was slower than `main`, and what fixes it**
  (#339, its first phase). The issue found the cig that `cigcompile`
  fetches to be the slowest way to run a script, and asked why musl runs
  the VM slower than glibc. It does not: on one commit the musl build
  takes 0.887 of the glibc build's time over the 25 compute programs. The
  release is old. 1.25.0 takes 1.256 times the time of a musl build of
  `main`, and was cut before the VM ran native code, which is also why a
  compiled program got none by default. A release from `main` fixes both.
  The study, its rows and the script that makes its ratios are in
  `docs/research/released-runtimes.md`.

- **Warmed from a profile, measured** (#279, slice 3). Decision 0008's
  third and fourth boxes are ticked. Over the 25 compute programs
  (instructions, the least of 33 runs a case), a warmed run executes
  0.6631 of the cold one and one warmed from a profile 0.6556: 0.9888 of
  plain warming, and 0.9785 over the 13 that keep native code. `nbody`
  goes from 0.5647 of its cold run to 0.4625, its float arithmetic
  compiled for the type each site saw. `fannkuch` is 2.3% heavier from a
  profile: its inner loop keeps every test and gains register moves
  (otmof-ops/cig-compile#137). A run never warmed executes what it did.
  On cigo a profile's guesses change no failed guess: every one is at a
  site no guess is made for (a comparison and jump on strings, a field,
  a map read by a string, a `+` of lists or strings). How often a guess
  made from nothing fails there, published as 1.4 a step, is 93 in
  1,000 of the steps the bodies count: the first count took a body's
  steps only at its return.

- **A warmed script with typed functions and no compiled loop runs its
  bytecode at the plain machine's speed** (#315). A warmed script runs
  on a compile of the VM of its own, and there was one, shaped like the
  machine a compiled program with bodies runs on, which runs a loop's
  other bytecode out of line. A script whose entry holds typed entries
  and no body has no body for that machine to look for, and paid for
  the looking. There are now two: the run starts on the one with bodies
  when its entry holds a body, and on one shaped like the plain
  machine, with the calls of a typed entry in it, when it holds none.
  Counted a turn at a time: a bytecode loop that calls a function with
  no typed entry is 3,269 instructions where it was 3,577 (what it was
  before typed entries), and one that calls a typed function 2,301
  where it was 2,537 (and 239 in native code on both). The machines a
  compiled program runs on, and the one a warmed script with bodies
  runs on, execute what they did, function for function; the binary is
  61,880 bytes larger.

- **A compiled program's start tests the padding before its native
  code eight bytes at a time** (#316). The zeros before section
  `native` run to the next multiple of 64 KiB, so how many there are
  follows the runtime's own length, and no hash covers them: a start
  holds every one of them to zero. It tested them a byte at a time
  (5.0 instructions a byte on x86-64), after reading them into a buffer
  that grew as it read (twelve reads for 63,968 bytes). It now reads
  them into one buffer of their length and folds them by words, with no
  early exit (0.22 instructions a byte). The rule and its message are
  what they were.
  - **What it saves:** with 63,968 bytes of padding the check goes
    from 338,836 instructions to 16,315, and with 7,880 bytes from
    50,483 to 3,809. A copy of `fib`'s stage `c` program padded to
    the first executes 326,065 instructions fewer (13,289,464 to
    12,963,399), and to the second about 50,000 fewer.

- **A warmed script loads a function's native code when that function
  is first entered** (#279). Until now a run that found an entry read,
  checked, sealed and mapped all of it at its first frame. A run now
  reads an entry's header, its rows and the section's tables, checks
  the MAC that covers exactly those, and reads no code. The first time
  a frame of a function with native code is on top, that function's
  code alone is read through the handle the run opened, checked against
  the MAC in its row, copied into a memory file of its own that is then
  sealed, and mapped.
  - **A function the run never enters costs no read of its code,** and
    a script's start no longer grows with the code kept for it.
  - **What binds a function's code to its entry is its row.** The
    header's MAC fixes every row when the run starts, and a row's MAC
    covers the entry's name, the function, the code's place and its
    bytes. Nothing read later is used unless it is the code this entry
    was signed with, whatever has happened to the file since. The run
    keeps its handle, so an entry replaced or swept while a script runs
    does not reach that run.
  - **A function whose code does not pass, or that the system will not
    map, runs its bytecode.** The others keep their native code, and
    the run says nothing. `cig cherry warm`'s proof and a run under
    `CIG_VALIDATE=1` load every function's code before anything else
    and take an entry whole or not at all.
  - **A compiled program runs no more than it ran.** For a turn of a
    loop inside native code, through a typed entry and in bytecode, the
    VM's functions execute the same instructions as before, counted by
    single-step traces of programs at 10 and 11 turns. At an entry into
    a function's native code one of them executes three fewer (211 for
    214): its registers are placed differently now that it has a second
    arm. A warmed script pays 19 instructions more at each
    entry into a function's native code than when its entry was loaded
    whole, and nothing more at a turn inside it.
  - **An entry holds at most 16,384 functions' code,** where it held
    65,536: each one a run uses is a mapping of its own, and a process
    may hold only so many (65,530 where Linux's `vm.max_map_count` was
    never raised).
  - **The loader's comparison is one loop with one bound.** Inlined
    into two callers it had come out of the compiler two ways, one of
    them a third slower. It is one function now, gathers every
    difference and tests once at the end, and compiles to wide loads:
    11 instructions for 32 bytes where it took 24.
  - **Held by** five tests that run a child `cig` under `strace` (no
    code is read before a function's first frame; none for a function
    never entered; a damaged function is alone on its bytecode; a
    damaged row or tables is a miss before any code is read;
    `CIG_VALIDATE=1` loads all of it at the attach), by an independent
    review of the safety argument, and by cig-compile's differential
    suite run against this change: 4,189 rows, none different,
    125 scripts warmed, 125 loaded, 105 ran native steps.

- **A start builds the standard library's names once, and walks the
  environment for the allocator's options once where it walked it 67
  times before `main`** (#306, items 4 and 6).
  `cig run` of a one-line script whose module is cached executes
  1.25 million instructions where it executed 1.43 million with
  13 variables in the environment, and 1.39 million for 1.87 million
  with a shell's 90; `cig --version` 0.62 million for 0.67 million, and
  0.71 for 1.05 with 90. The same system calls, and four fewer page
  faults on the VM.
  - **The names.** To check the names a module loads, the VM's loader
    built the whole prelude (13 modules, 106 built-ins) and hashed the
    names, and then the interpreter built it again. The loader now reads
    the names from the library's own tables and builds nothing; the
    built-ins under their names, which only an effect in a burn asks
    for, are hashed when one first asks. 132,000 instructions of a run on
    the VM. Each module's map is also made at its full size:
    30,000 instructions of a tree-walked run, which builds the prelude
    for its check and for its run.
  - **The allocator's options** (the static 64-bit Linux builds).
    mimalloc looked for each of its 47 options by comparing the option's
    name with every variable in the environment, and did so 84 times
    over in a `cig --version`: 124,000 instructions with 13 variables,
    4,900 more for each further one. 68 of those walks are made before
    `main`, 67 of them while cig hands mimalloc its arena; cig now walks the
    environment once before them, and where no variable begins
    `MIMALLOC_`, in either case, mimalloc makes them over an empty
    list. A further variable now costs a run 1,700 instructions where
    it cost 5,600. Nothing changes in what a `MIMALLOC_*` variable
    does, whenever it is set.

- **A compiled program's start reads its trailer, record and table
  into buffers made once** (#320). Every read through `read_at` went
  into a buffer that started empty and grew as it filled. The buffer
  now has room for the whole read before its first byte, up to 1 MiB,
  so it is made once. The length comes from the program's own file, so
  room is made for at most 1 MiB on its word: a file that ends before
  the length it gives is refused as it was, in the same words, whatever
  length it claims.
  - **What it saves:** `fib`'s stage `c` program makes 24 `read` calls
    where it made 44 (3 for 11 on the trailer, the record and the
    table) and 8 fewer `madvise`, and executes 18,008 instructions
    fewer (12,949,925 to 12,931,917). The six reads `read_at` makes in
    the run go from 33,311 instructions to 13,263, and most of what is
    left is the allocator's.

- **The loader holds mapped code to the code it read eight bytes at a
  time.** Before native code is made callable the loader compares the
  mapping with the bytes it checked. That was a slice's `==`, which is
  the C library's `memcmp`, and musl's goes a byte at a time: 7.0
  instructions a byte, 61% of what loading a 155 KiB section cost. The
  loader now compares by words itself (0.75 instructions a byte).
  - **What it saves:** loading the largest entry of the 25 compute
    programs (`nbody`, 155 KiB) goes from 1,787,016 instructions to
    818,255, and the smallest (`loop`, 3.5 KiB) from 82,792 to 63,035.
    Every warmed program executes fewer instructions (19,137 to
    969,324), and none of the 25 more. A stage `c` program's start
    goes through the same comparison.
  - musl's `memcmp` is under every other comparison of strings and
    bytes cig makes too: #309 is that question.

- **cig-cherry's first version, measured** (#279). On the 25 programs
  of `bench/compute`, warmed against cold:
  - **13 have loops the plan compiles,** and warmed they execute 0.56
    of their cold instructions at the geometric mean: `mandel` 0.11,
    `loop` 0.24, `fannkuch` 0.30, `sieve` 0.36, `deltablue` 0.43,
    `nbody` 0.57. In time, `mandel` goes from 26.5 ms to 4.4, `fannkuch`
    from 32.2 to 9.7, `loop` from 5.0 to 2.3 and `nbody` from 63.2 to
    35.5 (whole processes, medians of 30).
  - **Three execute more warmed:** `richards` 1.024, `maps` 1.015,
    `spectral` 1.005 of their instructions. A stage `c` program of each
    is slower than its stage `b` program by the same ratio, so it is
    the planned native code and not the cache
    (otmof-ops/cig-compile#117).
  - **The 12 with nothing to warm run as before.** `fib` is one: its
    gain as a compiled program is a typed entry.
  - **A run that was never warmed** makes exactly one more system call
    (an `lstat`), makes no file, and executes 8,467 more instructions:
    about 5,800 for one more top-level command in the command tree
    (#306) and about 2,600 for the lookup. The VM's own functions
    execute the same instructions for a turn of a loop.
  - **The differential suite** of cig-compile, with every script also
    warmed and run by `cig run`, compares 4,189 rows with the
    tree-walker and none differs.

- **cig's Linux binaries ask their allocator the ordinary way for
  ordinary alignments** (#302). The musl builds use mimalloc, and reached
  it through a crate that sends every request to mimalloc's aligned
  entry. mimalloc 3 serves that entry from a size class only where the
  class's block size is a power of two; any other size was allocated
  larger and aligned inside the block. Half of what cig allocates is of
  such a size (49% of 4.04 million allocations over 27 programs), and
  each of those cost 166 to 172 instructions to make and free where the
  short route costs 65. cig now calls mimalloc itself
  (`src/allocator.rs`) and asks as Rust's own allocator asks the C
  library: the plain entry when the alignment is at most 16 and at most
  the size, the aligned entry otherwise
  ([decision 0006](docs/decisions/0006-mimalloc-asked-the-ordinary-way.md)).
  Nothing a script can observe changes.
  - **What it saves:** 3.39% of the instructions the 25 programs of
    `bench/compute/` and two more execute (260 million of 7,673
    million), with no program heavier. `trees` executes 9.3% fewer,
    `csv` 8.6%, `json` 8.0%, `closures` 7.4%; a one-line script 45,000
    fewer of its 1.46 million. In wall time `trees` runs 3.7% faster;
    the others are not told apart from the control.
  - **What it trades:** the VM's general driver executes 23 more
    instructions a turn of the `closures` loop, inside a turn that
    executes 228 fewer in all; a program on that path that allocates
    little would show the 23, and none of the 27 measured is one.
  - **Dependencies:** the `mimalloc` crate is gone; `libmimalloc-sys`,
    which it wrapped, is a direct dependency at the version and with
    the options it already had.

- **A start builds the command tree once, and a command's arguments
  only when it is the command** (#297). Every `cig` built the whole
  command tree twice before it read its line: once to collect the words
  a crash report may keep, once to parse. Together with the walk, the
  hashing and the drops that was 57% of the instructions cig executes
  for a one-line script. The crash reporter's words are now a constant
  in the binary, held to the built tree by a test that prints what to
  add when a flag is added; and every `Subcommand` enum is declared
  with `defer`, so `cig run` builds `run`'s arguments and no other
  command's.
  - **A one-line script:** 2.48 million instructions in cig down to
    1.47 million, and 0.4 ms off the wall time of every start (least
    of 240 runs 1,577 to 1,275 microseconds on the VM, 827 to 513 for
    `cig --version`). CPU time 2,025 to 1,580 microseconds, page faults
    475 to 371.
  - **Nothing a user sees changes:** the help, the usage and the error
    text of all 81 command paths are byte for byte what they were, 430
    captures in all.
  - **A loop that allocates and frees gains less than that,** because
    what a turn pays the allocator depends on the heap the script
    starts with, and that heap is now less churned: `closures` runs 3.6
    instructions a turn more in the allocator (0.11%), so the start's
    gain is used up at about 277,000 turns. The VM executes the same
    counts. #302 is that work.

- **The VM's general path charges steps as its fast loops do: a compare
  and a subtraction** (#279, the first step of decision 0004's
  sampling). At every statement of a function whose registers carry
  cells, a `steps` instruction on the general path tested the budget,
  added to the count and rewrote the countdown. It now does what the
  fast arms do, and the rest moved to a function that runs only where
  the countdown ends. Counted on 27 programs, with and without a step
  budget: `closures` executes 4.2 million instructions fewer (42 a
  turn, 1.3%), `nbody` 1.7 million, `caught` 0.5 million, `trees` 0.3
  million, `callbacks` and `lists` 0.2 million, and nothing executes
  more. The fast loops are the instructions they were.

- **Compacting the runs index looks at no run folder** (#299, its first
  step). When the index of runs has doubled, a `cig run` rewrites it.
  The rewrite made three lookups for every run kept and two writes for
  every line; it now carries each line's own facts over and writes
  through one buffer. For that run in a home of 10,000 runs: 50,681
  system calls down to 441, and its CPU time from 112 ms to 45 ms. A
  run that does not compact is unchanged.
  - **Fixed with it:** after a compaction, a run's record that had been
    changed behind the index was taken as up to date, because the
    rewrite paired the record it had cached with a new look at the
    file. A line now keeps the time and size it had, so the change is
    seen. And a run's box flag is no longer dropped by a compaction
    that comes before the run has made its box folder.
  - **What a compaction no longer does:** it looked into every run's
    folder, and so picked up a box folder whose flag had never reached
    the index. That now waits for a rewrite from the folders
    (`cig runs --reindex`, or a listing that rewrites).

- **The benchmarks run again** ([the paper of
  2026-11-26](docs/BENCHMARKS-2026-11-26.md), its samples under
  `bench/results/2026-11-26/`): the same 25 programs, machine, core and
  builds of the other languages as the paper of 2026-11-25, fifteen
  hours on, with `cig run` on the VM by default, the VM's loop counting
  a loop turn's steps in one instruction and running `for x in xs`
  itself, and stage `c` freeing a loop's scratch registers once. The
  README's stage `c` section holds the new figures. The run also found
  three programs (`maps`, `strings`, `words`) that come out slower with
  their native code than as bytecode, where in the run before they were
  level; timed alone, two are 5% behind and `strings` is at the 3% line
  (otmof-ops/cig-compile#117).

- **The engines measured again on the new default, and `cig run` set
  against other languages.** Two documents, every figure in them made
  from the samples under `bench/results/2026-11-25-engines/` and made
  again by a second program:
  [`docs/ENGINES-2026-11-25.md`](docs/ENGINES-2026-11-25.md) has the
  compute programs on the tree-walker, the VM and the default, and
  `cig run` on the default beside Lua, LuaJIT, CPython, Node and Rust
  in the same rounds;
  [`docs/ENGINES-FIRST-RUNS-2026-11-25.md`](docs/ENGINES-FIRST-RUNS-2026-11-25.md)
  has what a script's first, second and later runs cost under the
  default, with a CPU free for the process a second run leaves behind
  and held to one, and the same for the build that lowered a script on
  its first run. The README's "How fast it is" quotes both. A
  development machine and builds of the source, not the test machine.
  `bench/compare/compare.py` gained what the measurement needed: three
  sides for the default (`cig-auto` with the module kept,
  `cig-auto-cold` a script's first run, `cig-auto-second` its second);
  `cig run` itself timed with its module kept on a cig whose default is
  `auto`; `--warm`, `--rest` and `--cool`, for passes of very short
  runs or of runs of very different lengths; and a wait between runs
  until nothing of the measured cig is left running. (#254, #259)

- **Under `auto`, a script is lowered after its second run, not its
  first.** As it was merged (the entry about `auto` further down),
  `auto` started `cig __lower` on a script's first run. Measured, that
  first run was past #259's bar of 10% over the tree-walker's:
  starting a process is a good part of a run of two milliseconds, on
  one CPU the run's exit waits behind the lowering, and a script that
  is run once never gets any of it back. Now a first run leaves an
  empty mark beside the modules and starts nothing, the second run
  leaves `cig __lower` behind, and the third is on the VM. The mark is
  removed by the lowering it leads to, and by `cig tin gc` once it is
  30 days old or sits beside a kept module; a script that is not a
  plain file gets none. `auto_lower = off` leaves neither mark nor
  process, and `wait` waits for the process on the second run.
  `--engine vm`, `--engine tree`, `--no-check` and a compiled program
  are as they were. `docs/decisions/0002-cig-run-on-the-vm.md` has the
  figures and what else was weighed. (#259)

- **A loop's two step counts are one instruction in the VM's fast
  loop.** Every turn of a loop starts with two `steps` in a row, the
  loop's own and its first statement's. The fast loop of a function
  without native code now reads them as one: its own table of the
  function's instructions has, where a `steps` is followed by another
  of the same nesting, a single word that counts both and goes on two
  words further. A turn of an empty `for` runs 140 machine
  instructions where it ran 175, in 19 cycles where it took 24. A
  budget that would end inside a pair is left to the general path,
  which runs the two one at a time, so a run stops on the line it
  stopped on. Machine instructions at stage `b`, against the runtime
  before: `loop` 0.87, `sieve` 0.93, `fannkuch` 0.95, `mandel` 0.96,
  and no program more; cycles `loop` 0.90, `sieve` 0.96, `mandel`
  0.97, `fannkuch` 0.97.

- **Counting a step is one subtraction and a branch, with a step budget
  or without.** Every statement of a script counts a step. The VM's
  fast loop did it by testing whether there is a budget and, when there
  is, comparing the count with it. An ordinary `cig run` has a budget
  (10 million steps) and every benchmark is measured without one, so
  what was measured was the cheaper of the two: with a budget
  `fannkuch` took 5.5% more machine instructions than without,
  `mandel` 4.0%, `loop` 3.1%. The interpreter now keeps a countdown,
  the steps that may still be counted before something has to be asked
  (the budget's end, or never), and derives the count from it. A fast
  arm subtracts from the countdown and leaves for the general path when
  it would pass zero; the tree-walker's own step does the same. A
  budget ends on the step and the line it ended on (`E515` is raised
  where it was), a caught `E515` goes on as it did, and native code is
  given its budget as before. Machine instructions against the runtime
  before, over the 25 programs of `bench/compute`: **on the VM with a
  budget 0.988** at the geometric mean (`fannkuch` 0.94, `mandel` 0.96,
  `loop` 0.97, `sieve` 0.97); **with none 0.9992** (`fannkuch` 0.995,
  `mandel` 0.995; none more than a tenth of a percent: `strbuild`
  1.0009, `maps` 1.0003, and the four start-up programs at most
  1.0009); **on the tree-walker 0.996** (`sieve` 0.99, `fannkuch` 0.99).

- **`for x in xs` runs in the VM's fast loop.** A turn of such a loop
  left the fast loop every time: `iternext` was run by the general
  path, about 350 machine instructions more than a turn of a counted
  loop, and entering the loop copied the list through the general path
  too, about 2,400. Both are now in the fast loop's second tier
  (`iterprep` where the source is a list; `iternext` whatever is
  walked). A turn of `for v in xs { n = n + v }` over a list of eight
  goes from 899 machine instructions to 382, and one over a list of
  two million, with the `push` that built it, from 1,177 to 753.
  Over the 25 programs of `bench/compute`, with no budget:
  `sieve` 0.75, `words` 0.90, `json-deep` 0.95, `nbody` 0.95, `csv` 0.97;
  17 within a tenth of a percent;
  `strings` 1.0023, `maps` 1.0017, `regex-ish` 1.0015, which is two more
  cases in that tier's dispatch (in the first tier the same two cases
  cost `mandel` and `loop` 4%, so they are not there). A loop still
  walks its list as it was when the loop began, a source that cannot
  be walked is the same `E405` at the same place, and no step count
  changes. `bench/micro/for-in-*.cig` make the figures again, and
  `tests/scripts/09-for-in.cig` holds whole loops (a list changed in
  its own loop, nested, `break`, a closure's loop variable, a map, a
  string) to the tree-walker.

- **A call between two bytecode functions asks nothing of the native
  code.** Each call the VM makes beside its fast loop asked the
  program's native code whether the callee had an entry, and in a
  program with native code each call and each return also asked
  whether the function coming on top had a body: a walk through the
  native code's tables, about 27 machine instructions a call in every
  program and about 63 in a stage `c` one. Every loaded function now
  carries one byte that says what the native code has for it (an
  entry, a body, both or neither; both, until the code is loaded,
  which sends the first call the exact way), and a call and a frame
  switch read it of the function they hold already. Machine
  instructions at stage `b`, against the runtime before: `fib` 0.94,
  `trees` 0.96, `spectral` 0.96, `dispatch` 0.97, `closures` 0.97, and
  no program more than 1.004. A benchmark run had shown `spectral`,
  whose top level is native and whose three functions are bytecode, at
  1.06 of its stage `b` program's time as a stage `c` program: it ran
  5.6% more instructions than the stage `b` program and runs 0.7% more
  now.

- **Benchmarks, 2026-11-25** ([the paper](docs/BENCHMARKS-2026-11-25.md),
  [its data](bench/results/2026-11-25/)): the 25 programs again, a day
  after the first run with stage `c`, on the same machine, the same
  core and the same builds of the other languages, with the VM's
  calls, its four-byte instructions and its start-up reworked and
  stage `c` reading lists and records. A stage `c` program takes
  0.98 times Lua 5.4's time at the geometric mean of the compute
  programs both have (1.37 a day earlier) and 0.48 of CPython
  3.12's (0.66); a stage `b` program 1.36 times Lua's (1.83)
  and 0.63 of CPython's (0.84). `hello` takes 2.2 ms as a
  stage `b` program (4.1), and a run no longer slows as its
  history grows: the second pass took 0.98 of the first, where it
  took 1.20. The README's stage `c` section is this run's.

- **Maps carry a shape, and a field is read with one compare.** A map
  a script writes as a record (`{x: 1, y: 2}`, or fields assigned by
  name one at a time) now has a shape beside its entries: a number
  every map has which got the same keys in the same order. Maps of one
  shape have the same keys in the same places, so a `getfield` or a
  `setfield` that found its field in one reads the next at the same
  place, with no hash and no key compared; a literal's keys take their
  shapes from the instruction that last added them. Nothing a script
  can see changes: the entries, their order, printing and equality are
  what they were, and a map without a shape (its keys were computed, a
  key was taken out, it has more than 32) is looked up as before. Only
  a key the script writes makes a shape, so their number is bounded by
  the script's text. Machine instructions at stage `b`, against the
  runtime before: `nbody` 0.85, `richards` 0.88, a loop that makes a
  record and reads it 0.92; a map used as a dictionary pays 1%
  (`maps` 1.01).

- **Native code reads a field where it lies, and asks the runtime for
  one instruction** (cig-native, interface 2: the context's spare word
  is `sites`, and three functions more, `fields`, `quick`, `elem`).
  `fields(reg)` gives a body the address of a map's first value, the
  bytes between two values and the map's shape; `ctx.sites` is the
  address of the cells in which the runtime keeps, for each field
  instruction, the shape it last found its field in and the field's
  place. When the two shapes are the same, the body reads or writes
  the value at that place. `quick(pc)` runs the one instruction at `pc`
  where the frame stands, without the interpreter's loop: a field or
  an element that owns memory, a map of another shape, an upvalue, a
  string, a builtin that calls no function of the script. It is not a
  guess that failed, and the runtime counts none; it answers 1 (ran), 0
  (nothing changed) or 2 (raised). `elem(dst, list, index)` puts an
  item that owns memory in its register for a `for x in xs`. A program
  built before this runs as it did: it asks for none of them.

- **A builtin's result is stored without a stall.** A value a builtin
  or a method returned, a string an interpolation built and a list or
  a map just made were moved to their register as one block: read back
  sixteen bytes at once from where the function had written them a
  field at a time, which a processor cannot forward, so each such
  instruction waited some fifteen cycles for the stores to reach the
  cache. The VM's second tier now reads the tag and the payload as they
  were written.

- **The VM's fast loop reads an instruction's own word.** The loop read
  each instruction from a decoded record of thirty-two bytes, made for
  the verifier and the general path, with every operand widened to four
  bytes. It now reads the word the file holds (the opcode and three
  operand bytes, four bytes in all) and widens what an arm uses: an
  eighth of the memory walked, no mask on a register number that is a
  byte, and one test fewer an instruction (a place the loop reads no
  word is marked with the `WIDE` prefix's opcode, which no arm has). A
  two-word instruction is run from its decoded form, by the same arms.
  **Arithmetic and comparisons store their result in place:** the kind
  and the payload go straight into the register, where the value was
  built in memory and copied. Machine instructions executed at stage
  `b`, against the runtime before: a plain loop 0.71, `mandel` 0.69,
  `fannkuch` 0.80, `spectral` 0.81, `deltablue` 0.81, `nbody` 0.83,
  `sieve` 0.86, `richards` 0.88, `dispatch` 0.88, `fib` 0.88, `trees`
  0.90, `closures` 0.96. Nothing a script can see changes.

- **A call and a return are cheaper on the VM.** `call` of a script's
  function and `ret` are not instructions the VM's fast loop runs, and
  each used to leave the loop for the general path's frame switch and
  start it again: about 540 machine instructions a call and return,
  half of what a recursive function's run cost. Both now switch frames
  beside the loop wherever nothing about them needs more (the callee is
  a loaded function of the script taking these arguments, the depth and
  the stack have room for it; the return closes no burn and goes back
  to a function without cells), and the loop goes on in the frame on
  top. Every other call and return takes the general path as before,
  so a wrong count of arguments, the depth limit and the stack's
  ceiling are raised where they were, by the code that raised them.
  Machine instructions executed at stage `b`, against the runtime
  before: `fib` 0.84, `trees` 0.90, `spectral` 0.91, `dispatch` 0.91,
  `closures` 0.94; a program that makes few calls runs the instructions
  it ran (a plain loop 1.000). The fast loop itself is not touched: the
  new code stands around it.

- **Native code asks the runtime for what owns memory** (cig-native,
  interface 2, three functions more: `push`, `copy`, `clear`). A body
  copies a number over a number itself; a string, a list, a map or a
  function is shared and freed by a count only the runtime keeps. Until
  now a body that met one where it moved or wrote over a value had the
  interpreter run that instruction and counted a failed guess, and a
  body whose guesses keep failing is given up: one `mov` of a list a
  turn could take a whole loop back to bytecode. `copy(dst, src)` makes
  the move, `clear(reg)` frees what a register holds before a number is
  stored there, and `push(list, value, dst)` is a list's own `push`.
  None runs an instruction, and none counts as a failed guess. A
  program built before this runs as it did: it asks for none of them.

- **Starting a run no longer gets slower as the run history grows**
  (#252). Every start read the whole run index to learn which runs may
  still hold a boxed hop's layers, and `cig run` read it again for the
  script's last good run; the index gains two lines a run, so a start
  cost more with every run ever made. Both are now answered from a mark
  beside the index (how far a scan had read, and what it had gathered)
  and the lines appended since. At 5,000 past runs `cig run hello.cig`
  went from 7.9 ms to 1.6 ms (81 to 5.1 million instructions) and a
  compiled `hello` from 3.0 ms to 1.3 ms (16.6 to 3.0 million), which is
  what each takes with no history. A mark is believed only for
  the file it was made from (the index's inode and its bytes where the
  mark ends); without one, and after the index is written afresh, the
  index is read whole once. An index that cannot stand in for the runs
  folder still sends a start to the folder, as before.

- **A call under a body runs to its return there** (cig-compile's
  decision 0008, section 7). A body hands the interpreter a stretch of
  instructions through the runtime's `run`; a `call` of one of the
  script's functions in that stretch used to end it, the body returned,
  the VM's loop made the call and entered the body again after it. `run`
  now makes the call and runs the callee to its return on frames above
  the body's, entering the callee's own body where it has one, and goes
  on. An error is the callee's frames' to catch first and then raised at
  the call in the body's frame, as at stage `b`; the depth limit, the
  step budget and the stack's ceiling fall where they fell. Where the
  stack has no room to carry a call, `run` stops at it as before.
  Nothing of the interface changes: a program built before this runs as
  it did.

- **The VM's calls are cheaper at every stage.** A new frame's
  registers are set to null without a call a register, and the fast
  loop no longer asks its second tier about a `call`, a `ret` or a
  `tailcall`. Counted in instructions on stage `b` programs: `fib`
  12.7% fewer, `spectral` and `trees` 9.7%, `closures` 6.7%, `dispatch`
  4.7%; a program made of builtin calls runs up to 1.6% more (`csv`).

- **A function with a body runs the rest of its bytecode at the speed
  of one without.** Between two resume points the VM's fast loop tested
  every instruction it went on to against the body's resume points; it
  now reads a table of the function's instructions that has none where
  a resume point is, and stops there by itself. A resume point the VM
  gives up has its instruction back.

- **Each of the VM's two machines is a function of its own**
  (`run_frame_on`), so a change to the machine with bodies moves no
  line of the code a program without them runs.

- **Benchmarks: stage `c`, measured** (`docs/BENCHMARKS-2026-11-24.md`,
  its raw data in `bench/results/2026-11-24/`). The 25 programs again,
  with a stage `c` program as a side: cig and cigcompile built from
  `main`, one laptop, every process pinned to one core. Where a program
  has native code it takes 0.52 of its stage `b` time (`mandel` 0.18,
  `fib` 0.26, `fannkuch` 0.30, `loop` 0.50, `sieve` 0.78), and 0.78 over
  all 21 compute programs: faster on 7, level on 14, slower on none. A
  stage `c` program takes 0.66 of CPython 3.12's time over those
  programs and 1.37 times Lua 5.4's. The README has the table.

- **Stage `c` programs: a function's body, run on the VM's frame**
  (cig-compile's decision 0008). A program's `native` section may now
  hold, beside its entries, a **body** for any function, the top level
  included: the function's own machine code, run on the frame the VM
  made for it. A body can stop at any instruction and the bytecode goes
  on from there, and whatever it has no machine code for the
  interpreter runs on the same frame, so every construct of the
  language is in every body. What a program does is unchanged: an error
  is still made by the interpreter (it runs the instruction the body
  stopped at), the step budget is exact, and calls, tries and burns are
  the VM's own instructions.
  - The VM enters a body at its resume points, which the compiler
    lists (a loop's start, the instruction after a call), where the
    stack has room; elsewhere, and with `CIG_NATIVE=0`, the bytecode
    runs, on the VM's fast loop as in a function without a body.
  - A body's machine code for an instruction covers its usual operands
    and tests for them; for any others the interpreter runs the
    instruction. A body whose tests keep failing (more than one in 16
    steps, over 64 failures) is no longer entered at that resume point,
    so a wrong guess costs a bounded amount and the loop then runs as
    bytecode.
  - `cig-native` is at version 2 and interface 2: the section gains a
    body table, a resume table and the rule the build chose bodies by;
    the context gains the frame's address, the runtime's three
    functions (`run`, `list`, `again`) and the frame's loop nesting.
    `Value` has a stated layout (a tag byte, then the payload); its
    size is unchanged.
  - `--cig-program` counts bodies beside entries
    (`2 bodies and 6 entries for x86-64, this machine's`).
  - A program with a body loads its native code before its first
    statement; one with entries alone at its first call, as before.

- **Stage `c` programs: native code under the VM** (cig-compile's
  decisions 0005 and 0006). A program may now hold a `native` section:
  machine code for some of its functions, each compiled for one row of
  argument types (ints, floats, bools, null). At a call of such a
  function with arguments of one of its rows the VM runs the native
  code; for any other call it runs the bytecode, as before. What the
  program does is the same either way: native code makes no error of its
  own (the interpreter's own operator makes it, from the operands native
  code hands back), the step budget is charged mark by mark, and the
  depth limit falls on the same call.
  - The payload format gains stage `c` and the `native` section, which
    lies on a 65,536-byte boundary so the program can map its code from
    its own file, read and execute and never writable. Only a stage `c`
    program has one (`docs/PROGRAMS.md`).
  - The code is loaded the first time the run calls a function of the
    script, after it is checked against the section table's sha256, the
    module it was compiled from and that module's functions. Where it
    cannot be used (another system than Linux on x86-64 and aarch64, a
    refused mapping, a section that is not this program's), the program
    runs its bytecode. `CIG_VALIDATE=1` loads it at the start and
    reports a damaged one as `E1050`; `--cig-program` says what it holds.
  - Native code is entered only where the stack has room for the calls
    the depth limit leaves it.
  - A stage `c` program's native section is machine code, trusted as the
    program's runtime is and not as its script is (`docs/PROGRAMS.md`,
    "Integrity, not authenticity"). `CIG_NATIVE=0` makes a program run
    its bytecode and never load its native code.
  - `cig-native`: a function has at most 16 entries, and the context's
    `steps_left` is -1 at a budget exit (the mark that spent the budget
    is counted), both now rules the runtime holds native code to.
  - A cig says in its own bytes which stages of program it runs
    (`program::runtime_stages`), beside its version, so a compiler does
    not build a stage `c` program on a runtime that cannot run one.
  - `cigscript::lower::lowered_with_cir` gives a compiler the IR a
    module was lowered from and the IR function behind each of the
    module's functions; `cig_bytecode::module_hash` and `Reader::hash`
    give the hash that names a module.
  - No compiler writes the section yet: cigcompile's `--stage c` is the
    next step. Stage `a` and `b` programs and `cig run` are unchanged.

- **The engines measured on cig 1.25.0 as released**
  (`docs/ENGINES-1.25.0.md`, `docs/ENGINES-FIRST-RUNS-1.25.0.md`,
  `bench/results/1.25.0-engines/`). The 1.25.0 notes carry figures from a
  development build of the change. On the release's own Linux binary, on
  the same development machine, the compute programs come out as they
  did: with its module in the tin `cig run --engine vm` takes 0.57 of the
  tree-walker's time on the 21 (faster on 19, level on 2, slower on none).
  cigo's script does not: the released tree-walker starts it in 36.2 ms
  where the development build took 53.4, the VM in 10.6, and a first run
  on the VM takes 305.9 ms, 8.45 times the tree-walker's. The README's
  "How fast it is" quotes the release's figures now.

### Fixed

- **`cig pin` and `cig check` know the release every builtin, function,
  method and hop option arrived in** (#352). The table both read
  (`src/since.rs`) held no method, three of a hop's options and nothing
  after 1.22.0: `cig pin` gave a script that calls `list.repeat` the pin
  `# cig >=1.0.0`, and `cig check` had nothing to say about
  `exhale [1].repeat(2)` under `# cig 1.25`, which 1.25.0 stops on
  (`E404`). Now the table has a row for each of the library's 177 names
  and each of the 28 options a hop accepts, and tests hold it: every
  name of the library has a row and every row a name, the same for every
  option key `src/stdlib/proc.rs` matches (read from its source, so a
  new arm is a failure that says where its row goes), and no row is
  newer than the release being made. **What arrived when was asked, not
  remembered.** Each released binary, 1.20.0 to 1.25.0, was asked for
  what it has (`cig --json language`, and one-line scripts): the six are
  the same, and `list.count`, `list.counts`, `list.extend`,
  `list.repeat`, `map.inc` and `string.count` are in none of them, so
  they say 1.26.0; 1.20.0 refuses the box's `watch`, `decoys` and
  `pass_reads` and 1.21.0 takes them. Before 1.20.0 there is no binary;
  the tree each release was cut from says `cig.version`, `cig.os`,
  `cig.arch` and `cig.run_id` arrived in 1.2.0, `proc.apply_layer` and
  `proc.discard_layer` in 1.12.0 and `apply_layer`'s `{home}` in 1.14.0,
  all of which the table took for 1.0.0, and that a burn's state map is
  1.1.0's with no `unburn` as with one. **A hop's options** count where
  they are written out in the call, the box's own under `box` among
  them: `proc.run(..., {box: {contain: true}})` needs 1.12.0,
  `{stream: true}` 1.13.0, `{reads: [paths]}` 1.20.0. A cig refuses an
  option it does not know, so a pin below one is an `E309`; options
  handed over in a variable say nothing. **A method is known by its name
  alone,** since a check does not know what a receiver is:
  `xs.repeat(2)` is `list.repeat` on a list, `string.repeat` (1.0.0) on
  a string, and the script's own function on a map that holds one called
  `repeat`. A literal receiver says which. For any other, `cig check`
  holds the pin to the oldest method of that name, and its `E309` names
  both readings (`.inc()` is `map.inc`, which arrived in cig 1.26.0, or
  a function called `inc` that a map of the script's holds). It is a
  warning, as every `E309` is, and it is not said at all where the
  script's own text gives a map a key or a field of that name
  (`{inc: f}`, `m.inc = f`, `m["inc"] = f`), so `--deny-warnings` does
  not refuse a script for its own function; `cig explain E309` has the
  second cause. `cig pin` counts the newest method either way, because a
  pin that is too high is safe and one that is too low is not, and says
  which name decided (`list.repeat decides the pin`; `decided_by` with
  `--json`). `cig check --json` keeps `needs` as what the script uses
  for certain, which is what the release corpus reads, and adds
  `needs_at_most`, what `cig pin` writes, and the `readings` of a call
  that has more than one. **`cig language` lists `pass`.** The module's
  eight functions were in the prelude and not in the catalogue, from
  1.20.0 on; the catalogue is read from the prelude's own list of
  modules now, and `docs/STDLIB.md` has the section. It also names where
  the promise for scripts is written ([docs/COMPATIBILITY.md](docs/COMPATIBILITY.md),
  #348; `compatibility` with `--json`).
  Tests: three that hold the tables and one the catalogue, nine of the
  walk and four of the commands, each seen failing against a planted
  fault, 38 faults in all.

- **A value nested millions of levels deep no longer aborts cig when it
  is dropped** (#351). `xs = [xs]` in a loop ended the process (exit
  134, a stack overflow) past 4,200,000 levels, `m = {a: m}` and a
  closure that holds a closure before 3,000,000, a chain of chains at
  5,000,000, on both engines: nothing a value points at had a drop of
  its own, so the compiler's glue called itself once a level. A list's
  items, a map's entries, a scope, a closure's cell and a chain's steps
  now count the drops running inside one another (`src/drops.rs`); past
  64 a container hands its storage over whole, and the outermost drop
  frees what was handed over in a loop. No script can see a drop, so
  none sees the change. A container freed costs four instructions more
  (an add to the count and a branch on its sign, twice), and a list a
  call more, its glue no longer inlined where it is freed: over the 25
  compute programs on the VM, instructions are 1.0009 of what they were
  (the most, `trees`, 1.0060); 1.0063 on a program that makes and frees
  a million small lists and maps, and 1.028 on a loop that makes
  nothing but one-item lists. Tests: each kind built past the stack and
  dropped on both engines; at the call depth's limit; on a 256 KiB
  stack; by a helper native code calls; at a thread's end; after a drop
  that unwinds. Each was seen failing with its guard taken out.

- **The FreeBSD asset is built on FreeBSD 14.4** (it was 14.3), and CI tests
  on the same. FreeBSD's packages for 14 are now built on 14.4, and `pkg` on 14.3
  refuses their catalogue, so neither job could install its toolchain. The asset
  runs on FreeBSD 14.4 and later.

- **The release's armv7 asset compiles again** (#319). It did not on main:
  cig holds the layout native code is compiled against with
  compile-time assertions (the context is 80 bytes, the helper table
  72, a register 24), and they failed wherever a pointer is four bytes,
  which is every 32-bit target. The next release would have come out
  without `cig-*-linux-arm`. No release has.
  - The assertions are now made on every target with 64-bit pointers,
    and are the same there. Native code is made for no other, and none
    is mapped on a 32-bit one (the loader is for Linux on x86-64 and
    aarch64, with 64-bit pointers: the variants of those two with
    32-bit pointers are refused where the loader is built), so a 32-bit
    cig has no use for the layout. The tag's release run is the full
    build of the asset.
  - **Pull requests now check the release targets that no CI job
    builds:** `cargo check` of the whole binary for
    `armv7-unknown-linux-musleabihf` and `aarch64-unknown-linux-musl`,
    a step of one Ubuntu job. The break went unseen from 2026-11-24
    until a dry run of the release on 2026-12-19, because only the
    release built a 32-bit target.

- **A long chain of copies lowers, and the same way in every process**
  (#312). `copy-prop` turns a use of a `stick` that is a plain copy into
  a use of what it was copied from, and resolves chains of copies to
  their first value. It walked the keys of a hash map to do it and gave
  a walk up after 1,024 links. In a function with a longer chain a walk
  stopped in the middle, or did not, by the order the keys came in,
  which is new for every process. Where it stopped, the IR no longer
  verified, the lowering failed, the script ran on the tree-walker, and
  the module cache kept that verdict for every later run.
  - **The answer was never wrong;** the script lost the VM. Of six
    processes given one function of 3,000 chained copies, one lowered
    it and five did not.
  - Every chain is now walked to its end, each link once, with the
    keys taken in order. A chain of 1,024 links or fewer lowers to the
    bytes it lowered to before.

- **Nothing compressed is read into memory without a ceiling.** Two
  readers had none. A run's compressed journal (`journal.jsonl.zst`)
  was decompressed whole, however large it came out, and a run can
  arrive from another machine in a parcel: a few kilobytes of zstd can
  stand for gigabytes. It is now never decompressed past one gibibyte,
  the ceiling the tin already gave an object that does not say how
  large it is; one that would come to more is refused, a journal
  larger than that is left plain when its run ends, and making a
  compressed journal plain again streams it to the file where it held
  it whole. A parcel's `manifest.json` was read whole from the gzip
  stream by `cig unparcel --show`, by the check of a parcel's pass and
  by the import; it is now read under a ceiling of 64 MiB (a parcel of
  some 400,000 files), one that says it is larger is refused before a
  byte of it is read, and `cig parcel` refuses to write one, so cig
  makes no parcel or journal that it would refuse to read back.
  Unpacking a parcel's files to disk is bounded by the disk, as it
  was: a refused or failed import removes what it unpacked.

### Internal

- **A run says how many resume points its bodies gave up** (#279, slice
  3; internal, for tests). The line a warmed run appends to the file
  `CIG_INTERNAL_NATIVE_STATS` names now ends with `closed=<n>`: the
  resume points of its held bodies that the give-up rule closed, where a
  body's failed guesses and leaves outran its own work and the bytecode
  took the point back. A compiled program writes the same line when it
  loaded native code, with `attached` the bodies in its section's tables,
  `loaded=yes` and `unit=no`; until now it wrote none, and cig-compile's
  differential suite, whose builds from a lying profile are compiled
  programs, could not hold them to a floor of closed points (its decision
  0010, sixth box). The count is read from the driver's own table when
  the run has ended, where a closed point is marked, so nothing is
  counted where a point closes: no machine runs an instruction more, and
  a body's cell keeps its 144 bytes. A compiled program that loaded no
  native code looks at one cell at its end and writes nothing; one that
  loaded some reads the variable once. Tests: a body whose guard fails
  at every entry closes its point, and a point closed twice counts once;
  the VM's always-failing landing says it closed one point, and the
  landing that is kept says none; a compiled program whose body leaves on
  a guess at every call (hand-assembled, x86-64) says `closed=1`, while
  one entered whatever its guesses do, and one that stops without the
  mark, say `closed=0`, and nothing is written without the variable or
  with native code off. Each was seen failing with the count held at
  zero, or with the line written where no native code loaded.

- **`again` reports its miss to the observer, and a guess's leave is
  counted** (#279, slice 3; decision 0008's fifth box). Two things the VM
  needs before native code can hold a value on a guess. A body that
  leaves on a guess sets one bit of the native context's flags before it
  returns (`cig_native::Context::LEFT_ON_A_GUESS`, bit 1; bit 0 stays
  an entry's), and the VM counts that leave as a failed guess of the
  body, under the give-up rule it had and in the same pair of counts: a
  landing whose guard always fails, in a body that counts nothing else,
  is closed after 64 leaves, or after 128 where the body had counted
  1,024 steps of its own or more before the first look, and is not
  entered again in that run. Until now nothing counted a stop that did
  not come through `again`, and such a landing would have been entered
  at every turn. And where a run has a recording open, a miss that
  `again` is asked about widens its site's record by the operands it
  met, as the recording's own loop does; a compiled program records
  nothing. No run reaches either today: no compiler makes held guesses
  yet, so no body sets the bit, and a recorded run attaches no native
  code, so it has no body to miss in. What a run pays is the two tests
  counted below. The
  rule keeps one pair of counts a body, not one a resume point, so a
  healthy loop's steps can keep a failing landing, and a failing
  landing's leaves can close a healthy loop's point: the decision says
  so, and a test pins both ways. Counted a turn at a time on three
  compiled programs and three warmed scripts: an entry into a body is 2
  instructions more (the read of the bit), a miss is 3 more (the test
  for a recording), and every other function executes what it did.
  Measured on cigo's thirteen commands, warmed with the 23 bodies
  `cig cherry warm` makes of it today: 28 misses in 302,872 steps of
  the bodies' own, never 64 of one body in a run, so no resume point is
  looked at and none is closed.

- **Two tests say what they mean on any runner** (#339, #329; internal,
  tests only: nothing a user sees changes).
  - **The doctor's golden text no longer depends on the runner's
    speed.** A diagnosis has a budget of 80 ms, and once it is spent the
    later causes are not probed. On a loaded runner the first probe of
    `e508-missing-parent.cig` took all of it, the third cause was never
    probed, and `corpus_diagnoses_match_golden_output` got "no known
    cause matched" where the golden file holds the verdict. The tests
    now set the budget themselves, through
    `CIG_INTERNAL_DOCTOR_BUDGET_MS`: a whole number of milliseconds that
    stands in for the 80, read once. A value that is no whole number
    changes nothing, and 0 is a budget the first probe spends whatever
    the clock says. The corpus's environment gives a diagnosis ten
    minutes, so a golden file holds what every probe finds; without the
    setting the budget is the 80 ms it was. Two new tests run that
    script with a budget of nothing (the first cause's evidence, the
    others "not run", no verdict) and with one no runner spends (the
    golden text). With a probe slowed by 100 ms the corpus test fails
    with that runner's text where the setting is not read, and passes
    where it is. The doctor's unit tests get a budget of their own too.
  - **`a_hop_cannot_use_io_uring` no longer fails as root.** Both of
    its scripts ask for `contain`, which is refused as root (`E777`)
    even where a box can be made. After that refusal the test asserted
    that no box can be made here, where it meant that `contain` cannot
    be had here. It asserts that now, as the other `contain` tests do.

- **`cig-native` gains the bytes of a profile** (#279, slice 3; decision
  0005's last box): `cig_native::profile`, what earlier runs of a module
  found warm and what their sites saw, in one canonical form. The reader
  refuses every other form at the byte it stops (out of order, repeated,
  reserved bits, a site that saw nothing, a count past the end), never
  allocates past what the input can hold, and is fuzzed beside the
  section's reader; the writer refuses what the format cannot hold; a
  merge of two profiles is the same in either order. The run's export
  writes one (`cig __feedback --profile`, below); the compiler's reader
  comes next.

- **Decision 0008: exits for guesses** (#279, decision (d);
  [the record](docs/decisions/0008-exits-for-guesses.md)), the runtime's
  half of how native code made from what a script was seen to do gives
  a wrong guess back to the VM. An operand guess never leaves its native
  code: its miss is counted and reported, so the next build drops it. A
  guess that keeps a value in a machine register leaves only at a
  landing or just after the instruction that failed its guard, with the
  frame whole, marked in the native context so the VM counts it into the
  give-up rule; nothing is compiled in a run, and what a run learned of
  its guesses is kept for the next build. The generator's half is
  otmof-ops/cig-compile's decision 0010.

- **`cig-native` states the layout native code is compiled against as
  constants** (otmof-ops/cig-compile#132). Internal: nothing a script
  or a tin sees changes. `cig_native::layout` gives where each field of
  the context and of the helper table lies, and the two sizes (80 and
  72 bytes), as plain numbers: the layout of the 64-bit targets, the
  same in every build of the crate. A code generator writes those
  offsets into x86-64 and aarch64 code from whatever host it runs on;
  cig-compile's takes them today with `offset_of!` from its own build,
  which on a 32-bit host is another layout, and moves to these under
  that issue. The assertions that hold the layout where pointers are 64
  bits now hold each constant to its field and name every field, so a
  field that moves or is added does not compile until its constant
  moves with it; and every build, whatever its pointer width, checks
  the constants against the 64-bit layout written out field by field.

- **The internal command can write what a run recorded as a profile**
  (#279). `cig __feedback --profile FILE <script>` prints the record as
  before and writes the same records to FILE in the profile's bytes
  (`cig_native::profile`), which is what cig-cherry reads: the module's
  hash, every function a recording reached, and for each site the sets
  of its operands, the keys of a field's shapes, a call's callee or a
  method call's receiver. `--function` chooses what is printed; the file
  holds every function.
  - **The profile says no more than the run saw.** A shape with a key
    the format has no bytes for (an empty key, one over 4,096 bytes) is
    left out and its site marked as having seen more, and a site that
    saw nothing is not written. The header says that the run took no
    samples and how many steps its recording lasted, 0 for a whole run.
  - **A script's first run writes the profile its later runs write.**
    The run that lowers a script holds its module without the hash a
    profile names it by, and takes the hash from the bytes it lowered.
    Its profile is, byte for byte, the one a later run writes from the
    module the tin kept: held on five scripts, and on the two loaders
    directly.
  - **A profile that is not written is said, and the command does not
    end with 0.** A run that ends with a status of its own keeps it; a
    `--profile` that names no file is refused before anything runs
    (`E800`).
  - **The file is written whole, and never through a link.** It is
    written to a new file beside it, under a short name of its own,
    and renamed into place, after a run that fails too: a killed run
    leaves the file that was there or none (and can leave the temporary
    file). A symlink at FILE is replaced by the file, and the mode of a
    file that was there is not kept.

- **cig-cherry's feedback, the first code: the VM can record what a
  function's sites saw** (#279, decision 0003). `src/vm/feedback.rs`
  holds a function's record, one entry for each instruction: the kinds
  of value an arithmetic or a comparison met, the shapes a field read
  found, a call's callee, a method's receiver. While a recording is
  open the machine runs its frames on the general path with an
  observer in front of every instruction, for 1,024 steps; a run makes
  at most eight. Nothing opens a recording in an ordinary run yet (that
  is decision 0004's warm test, still to come); an internal variable
  opens one from a run's first instruction, for the tests.
  - **A run that records nothing executes what it did before.** The
    drivers and fast loops of both of the VM's machines are the same
    instructions in a build with this change and a build without. Counted
    on 27 programs, with and without a step budget, the 21 compute
    programs come to 1.0000 of their instructions, and a traced run
    shows every function of the VM executing the same count. A run pays
    once, about 1,100 instructions, for looking the variable up.
  - **A recording changes nothing a script can see.** The VM's own
    tests run under all four body styles with recordings open, and
    4,697 recorded runs of 61 scripts gave the output, error, position
    and step count of the same runs unrecorded.
  - **What one recording costs:** 0.3 to 2.8 million instructions on the
    compute programs, 0.6 million on `closures`.
  - **An internal command prints what a run recorded** (decision 0003's
    fourth box). `cig __feedback <script>` runs the script on the VM
    with a recording open from its first instruction and prints, after
    the script's own output, each function's record: one line a site,
    with the kinds of value, the keys of the shapes, the callee or the
    receiver it saw. `--steps N` records for N steps and `--function I`
    prints one function. The command is hidden, never trials or falls
    back to another cig, and refuses an engine other than the VM. What
    it prints is not a public format: cig's own tests read it. A run
    that does not use it pays nothing for it: a command's arguments are
    built only when it is the command being run (#297, above).
  - **The differential suites run with a recording open** (decision
    0003's fifth box). Every script of `tests/engines.rs` (89) and of the
    suite against 1.20.0 (24) also runs through `cig __feedback`, once
    recorded for the whole run and once for three steps, and must leave
    what the same run leaves unrecorded and what the tree-walker leaves:
    output, exit status, files, the tin, the run's record. A recording
    that never opened would pass that, so the tests read the record too:
    a function started in every script the VM runs, and floors on the
    scripts with a site and on the sites in all.

- **`bench/compare` makes the "within 10%" keys only for the two pairs
  they are about** (a script's first and second run on the default
  against the tree-walker's). They were made for every pair, so the
  stored numbers of every earlier run no longer matched what
  `check.py` computes; they match again, for every results folder.

- **cig-cherry's types, the first code: every value tag has one name,
  and a set of tags is one type** (#279, decision 0005). `cig-native`
  names all eleven tags of a value (`STR`, `LIST`, `MAP`, `FUNC`,
  `BUILTIN`, `MODULE` and `CHAIN` beside the four native code writes,
  and `TAG_COUNT`), and cig's `Value` takes each of its discriminants
  from them, so the runtime and the code generator have one list of
  numbers. `cig_native::tagset::TagSet` is a set of tags in sixteen
  bits, eleven used and five reserved: what a compiler proved of a
  register and what a run saw in it are both one of these, joined by
  OR and stored as two little-endian bytes. `Value::tag()` gives a
  value's tag and the CIR's `Ty::tags()` the set a proven type is.
  Nothing reads them yet, and no number and no behavior changes.

- **Three decision records for cig-cherry** (#279, decisions (b), (c)
  and (i)). `docs/decisions/0003`: what the VM is to record about a
  site, and how: outside both fast loops, by an observer on the general
  path for a short stretch of a run once a function is found warm.
  `docs/decisions/0004`: how a function is found warm (a sample taken
  where the countdown above already ends, so the path that takes none
  costs nothing more) and the profile a run keeps beside its module.
  `docs/decisions/0005`: one lattice for proven and observed types, a
  set over a value's run-time tags, to live in `cig-native`. Nothing of
  them is built yet but the countdown.

- **The paper tools quote another run exactly.** `report.py` and
  `check.py` take `--earlier NAME numbers.json`: a template reads that
  run's numbers with `{{earlier:NAME:KEY}}` and sets this run beside it
  with `{{table:since:NAME}}`, each side's median time here over its
  median there. `check.py`'s part was written from
  `bench/compare/SPEC.md` alone, as the rest of it was, and the two
  agree byte for byte.

- **`bench/compare` takes stage `c` as a side** (`stage-c`,
  `stage-c-dry`, and `stage-c-off` for the same program with
  `CIG_NATIVE=0`), records what of each program got native code
  (`native.tsv`), renders "stage c against stage b", and pins every
  measured process to the CPUs `--cpus` names. `check.py` was written
  again from `SPEC.md` alone; the two scripts agree on every number of
  the 2026-11-15 run, which renders unchanged, and of the new one.

- **`cig-native`: what a program and its compiler agree on about native
  code.** A new crate in the workspace, for programs built at stage `c`
  (cig-compile's decisions 0005 to 0007): the layout of a program's
  `native` section, written and read by one piece of code; the 64-byte
  context native code shares with the VM; and the loader that maps a
  section's code from the program's own file, read and execute and never
  writable, and calls it. The reader treats a section as hostile data,
  and a section has one encoding: what is read is written back the same.
  Mapping is safe and gives nothing to read or call; making a mapping
  callable is one `unsafe` step, where the caller answers for the bytes;
  a call is checked against its entry. The loader is built for Linux on
  x86-64 and aarch64, and every `unsafe` block of the crate is in it.
  Nothing in `cig` uses the crate yet.

- **Types across calls** (`cigscript::lower::cir::infer`,
  `docs/LOWERING.md`): an analysis of the IR that gives every value and
  variable of every function a type, for each row of argument types the
  script calls the function with. A call's argument types are the row
  its callee is inferred under, and the callee's result is the call's
  type; a function keeps at most three rows, and a fourth makes it
  `dynamic` in every argument. A type other than `dynamic` holds in
  every run: a variable another function can write is `dynamic`
  everywhere, and an `int` divided by an `int` is `dynamic` (an `int`
  when it divides, a `float` when it does not). It is what a stage `c`
  program's native code is compiled from (cig-compile's decision 0005).
  Nothing in `cig` runs it: no behavior changes.

## 1.25.0 — 2026-11-23

`cig run` can run a script on the bytecode VM. `cig run --engine vm` (or
`CIG_ENGINE=vm`, or `cig config engine vm`) lowers the script to bytecode
once, keeps the module in the tin, and runs it on the VM that until now
only a program built by `cigcompile build --stage b` reached. A script's
output, its errors and their positions, its journal and what it leaves on
disk are the same on either engine, held by a suite that runs both; a
script the lowering does not take runs on the tree-walker, and the run's
record says so. The lowering is one copy now, in cig, for `cig run` and
cig-compile alike, and two defects in it are fixed: both are in stage `b`
programs built by cig-compile 0.5.0 (the two "Fixed" entries below). The
static x86_64 build copies with its own routines (#251).

The tree-walker is still the default. A first run on the VM pays for
lowering the script before it starts: 1.11 times the tree-walker's time
for `hello`, 3.18 for a script of 500 lines and 7.36 for cigo's script of
20,664 lines. The VM becomes the default when that cost is gone (#259).

Timed on one development machine, on this change's own build (the release
build, whole processes, each engine with a cig home of its own;
`docs/ENGINES-2026-11-22.md` and `docs/ENGINES-FIRST-RUNS-2026-11-22.md`):
with its module in the tin, `cig run --engine vm` takes 0.58 of the
tree-walker's time on the 21 compute programs of `bench/compute` (faster
on 18, level on 3, slower on none), and cigo's script starts in 10.9 ms
against 53.4.

- **`cig run` on the VM (#254).** `cig run --engine vm` (or
  `CIG_ENGINE=vm`, or `cig config engine vm` for a default) runs a script's
  bytecode on the VM, which until now only a program built by `cigcompile
  build --stage b` reached. `cig light` takes the same flag.
  - **One lowering.** The lowering (source to CIR to bytecode) moved here
    from cig-compile as `cigscript::lower`, with its tests and its
    reference (`docs/LOWERING.md`), so that `cig run` and `cigcompile
    build` use one copy; cig-compile drops its own in a change of its
    own. Two defects in it are fixed on the way (the two entries below).
  - **Lowered once.** A script's module is kept under the tin
    (`<state>/tin/modules`), found by the SHA-256 over this cig's build,
    the lowering's version, the level and the script, and used only when
    its MAC verifies under this machine's module key, a file in the keys
    directory. Only a plain file is opened, and nothing past its headers
    is read before the MAC verifies. A module holds the script's names and
    literals as the script does, and is kept as the tin keeps any file
    that is not a secret: owner-only, not encrypted. `cig tin` and `cig
    doctor` count the modules, and `cig tin gc` removes another build's and
    any not loaded for about 30 days; each is safe to remove.
  - **The same run.** `tests/engines.rs` runs a corpus on both engines,
    lowered and from the tin, as a real run and as a dry run, and compares
    what each run leaves: its exit status and what it printed (with the
    folder and the run id taken out), the files in its folder, how its
    record says it went, and its journal. CI runs the suites that run
    scripts a second time with the VM as the engine, and the VM against
    the 1.20.0 release. No script fails to run because of the VM: one the
    lowering does not take, fails on or crashes on runs on the
    tree-walker. A run's record says which engine ran, where the VM's
    module came from, and why the tree-walker ran a script that asked for
    the VM, and `cig runs <id>` shows it.
  - **A pinned script** still runs on the cig it names: `--engine` is
    taken out of what is handed to that cig, which may be from before the
    flag, and the choice goes with the run as `CIG_ENGINE`.
  - **The tree-walker is still the default.** With its module in the tin
    the VM takes less time (`docs/ENGINES-2026-11-22.md`); a first run
    pays for lowering the script
    (`docs/ENGINES-FIRST-RUNS-2026-11-22.md`). Each choice and its reason
    is in `docs/decisions/0002-cig-run-on-the-vm.md`.

- **Fixed: a function that runs before a declaration it reads.** Found by
  the engine suite. The interpreter looks a name up as the script runs, so
  a function called before a name's own statement has run finds the next
  one out, or none (E501). The lowering read the name's slot instead,
  which is empty until then: a program built at stage `b` printed `null`
  there, or wrote the wrong variable. The lowering now declines such a
  script (`tests/lower_names.rs` has each shape, `docs/LOWERING.md` the
  rule): `cig run --engine vm` runs it on the tree-walker and says so in
  the run's record, and `cigcompile build --stage b` refuses it where
  stage `a` builds it.

- **Fixed: a function given a second name after it is called.** Found in
  review, by running generated scripts on both engines. Where a `pull` is
  called and then named again (`roll g = f`), the bytecode read the
  call's function from the new name's slot, which is empty until that
  statement runs: the call failed with `cannot call null` (E404), and
  where the new name was assigned again afterwards, a later call of the
  `pull` ran the wrong function. Programs built at stage `b` by
  cig-compile 0.5.0 have it; the tree-walker and stage `a` never did. A
  direct call now reads the slot the `pull` itself was declared into
  (`tests/walker/resolve-alias.cig` and the `pull-aliased` programs of
  `tests/lower_bc.rs` hold it).

- **`bench/compare` measures `cig run` under each engine.** Three sides,
  `cig-tree`, `cig-vm` and `cig-vm-cold` (the VM with nothing in the tin),
  each with a cig home of its own, and in `SPEC.md` their pairs, labels
  and table; `check.py` was brought to the new specification apart from
  `report.py`, and the paper of 2026-11-15 still renders byte for byte
  from both. `bench/bench.toml` gains `lines-500`, a start-up case of a
  script of 500 lines.

- **Benchmarks against other languages (`bench/compare`, `bench/ref`).** The
  25 programs of `bench/compute` written again in Lua, Python, JavaScript
  and (eight of them) Rust, each held to one rule, the same program
  statement for statement, and read against its CigScript program by
  independent reviewers three times; where a language's usual way to write
  a step is native code, that version is in `bench/ref/idiom` and measured
  beside the translation. `compare.py` times every program on every side,
  every run's output checked byte for byte, each round in a random order;
  `report.py` makes every number of a document from the raw samples and
  `check.py`, written apart from it to the same definitions (`SPEC.md`),
  makes them again. The first run, cig 1.24.0 and cigcompile 0.5.0 as
  released, is `docs/BENCHMARKS-2026-11-15.md`, its raw data
  `bench/results/2026-11-15/`, and the README's new "How fast it is". It
  found that a run's start-up grows with cig's run history (#252).

- **The static x86_64 build copies with its own routines (#243, step 0).**
  A release of cig for Linux is static on musl, whose `memcpy` on x86_64
  is the string instruction: tens of cycles to start however little it
  copies. cig copies little, often (about 720,000 small copies in a run
  of `regex-ish`), and on the test machine `memcpy` was 41% of the
  tree-walker's cycles on `regex-ish` and 24% on `strings`, where the
  same code on glibc spends 9% and 13% in its copy. `crates/cig-copy` is
  a `memcpy` and a `memmove` with no start-up cost: a size up to 128
  bytes goes in loads that overlap, every one made before the first
  store; a larger size 64 bytes at a time; from 2048 bytes a forward copy
  uses `rep movsb` where the processor says it is fast. SSE2 only.
  `build.rs` has the linker wrap the two names for the `cig` binary on
  x86_64 musl, so the program, its allocator and the C library all call
  them, and a build without them does not link. Measured on the test
  machine (run `cs-copy-c1`; the 21 programs of `bench/compute`, 11
  interleaved rounds, medians, every output right): **the tree-walker
  takes 0.840 of its time at the geometric mean** (`regex-ish` 41.0 to
  26.2 ms, `strings` 21.0 to 15.0, `json` 73.2 to 54.1, `maps` 41.1 to
  31.6, `closures` 53.1 to 41.8, `fib` 62.7 to 50.9; no program slower),
  **the VM 0.899** (`regex-ish` 33.2 to 19.8, `strings` 15.2 to 10.0,
  `json` 68.1 to 52.4, `maps` 30.3 to 23.7; the compute programs within
  3% either way). `memcpy` goes from 41% of `regex-ish`'s cycles to 10%.
  Against the same tree built on glibc with mimalloc, the static build
  is now at 0.979 and 0.951. Every other target keeps its C library's
  routines.

## 1.24.0 — 2026-11-14

Short runs cost what they do, and a compiled program runs as fast as the
interpreter. A run that burns nothing no longer makes its record durable:
seven `fsync`s to none, which was most of what a compiled hello, `cigo
--version` or an allowed call of cigo's agent hook spent (a compiled
hello 14.6 to 1.8 ms with the home on a disk). The record is made durable
at the run's first burn, and a run that burns is exactly as durable as
before; what a power cut can now leave for a run that changed nothing is
in `docs/BURN.md`. A program compiled at stage `a` resolves its names and
runs within 1% of `cig run` (it ran up to 1.65 times its instructions).
The bytecode VM's own instruction costs less on loops over numbers and
indexes. A program's output, errors and their positions, its journal and
every step budget are as before (#213, #230, #235).

Timed as it ships (the release build, whole processes, cig's
`bench/compute`, programs that burn nothing as dry runs, one machine): a
stage `b` program takes 1.37 times Lua 5.4.9's time at the geometric mean
(1.49 in 1.23.0), with `spectral` at 0.61 of 1.23.0's time, `loop` 0.76
and `mandel` 0.77; it is faster than `cig run` on all 21 compute
programs, 1.48x at the median.

- **The VM's own instruction costs less on loops over numbers and indexes
  (cig-script#230 step 7, #235; `docs/BYTECODE.md`).** The fast loop takes
  the frame's registers once instead of checking and offsetting every
  register number at every read and write; each arithmetic and comparison
  instruction handles its numbers where it is matched instead of going
  through two more dispatches, and `/` of two ints and arithmetic mixing
  an int and a float no longer leave the fast loop; and overwriting a
  register that held a number, a bool or null no longer calls the code
  that drops a value. A turn of the plain counting loop takes 332 machine
  instructions (was 392). On cig's `bench/compute` the VM executes 37%
  fewer instructions on `spectral`, 27% fewer on `loop`, 26% fewer on
  `mandel`, 18% fewer on `deltablue`, 10% fewer on `fannkuch`, 9% fewer on
  `nbody`, 8% fewer on `dispatch`, 6% fewer on `richards` and 5% fewer on
  `sieve`, and none more. Values, errors, their positions and every step
  budget are unchanged. A `bench-stats` build's opcode table
  (`CIG_VM_STATS=1`) now counts every instruction once: a call, a return
  and a tail call between compiled functions were not counted at all
  since 1.23.0.
- **A compiled program runs its script as fast as `cig run` does
  (cig-script#213; `docs/PROGRAMS.md`).** A program compiled at stage `a`,
  and `--interp` on a stage `b` one, skip the check (it ran when the program
  was compiled), and the check is also what tells the tree-walker where each
  name lives, so such a program looked every name up by name at every read:
  up to 1.65 times the machine instructions of `cig run` on the same script
  (mandel), 1.52 (fannkuch), 1.41 (nbody). Its names are now resolved by
  the check's own walk with its diagnostics off: the top level before the
  first line, each function's body the first time it is called. The seven
  programs counted now run within 1% of `cig run` both ways, and cigo's
  start (`--version`) gains 2.3 million instructions of its 369 million
  (resolving it all at the start cost 21.6 million, about 7 ms). Nothing is
  reported, and a name the walk cannot place is looked up by name as
  before. `cig run --no-check` resolves the same way, and the run's timings
  name the step `resolve`.
- **A run that burns nothing flushes nothing to the disk (`docs/BURN.md`,
  "When a run's record is durable").** A run still writes its record when it
  starts and when it ends, and `cig runs` lists it while it runs and after;
  what changed is when the record is made durable: at the run's first burn,
  before anything of that burn happens, or before a `reads: true` hop starts
  (it is journaled only after it runs), in the order the start used to flush
  it, and not before. A run that burns nothing (a compiled hello, cigo's
  allowed agent-hook call, `--version`) made seven `fsync`s and now makes
  none. A run that burns is exactly as durable as before from its first burn
  on. After a power cut or an operating-system crash, a run that burned
  nothing may be missing from `cig runs` or listed `interrupted` with no
  burns; a record of such a run that is empty or cut short is listed
  `interrupted`, "burned nothing", not `damaged`; `cig unburn` of such a run
  with no journal says there is nothing to unburn; `cig doctor <id>` of an
  interrupted run with no burns says it stopped before it burned anything
  instead of `E706`.

## 1.23.0 — 2026-11-14

Calls at a fraction of their cost. A method is found without a scan of
its type's table and called without an argument vector, on both engines;
a string made by interpolation, `+` or `join` is written into one buffer
and copied once. The bytecode VM keeps built-in calls, interpolation and
list and map building in its fast loop, remembers at each method call
the method it found, and runs a call, a return and a tail call without
leaving its frame loop, on a frame record of 64 bytes that owns nothing.
Nothing a program can observe changes: output, errors and their
positions, the journal and every step budget are as before (#235, #230).

Timed as it ships (the release build, whole processes, cig's
`bench/compute`, programs that burn nothing as dry runs, one machine):
a stage `b` program is now faster than `cig run` on all 21 compute
programs, 1.45x at the median (in 1.22.0 it was slower on nine); it
takes 0.72 of the time 1.22.0's took at the geometric mean, and `cig
run` itself 0.89 of 1.22.0's. Beside the same programs in Lua 5.4.9 a
stage `b` program takes 1.49 times Lua's time at the geometric mean
(2.06 in 1.22.0), and less than Lua's on `strings`, `regex-ish`, `maps`
and `lists`.

- **A call, a return and a callback cost the VM a third less (cig-script#230
  step 3, #235; `docs/BYTECODE.md`).** A call of a compiled function, its
  return and a tail call change frames in the VM's frame loop instead of
  going through the general instruction path; the callee is tested where
  it lies instead of being copied out; a frame's record is 64 bytes that
  own nothing (was 136, with two lists and a shared pointer to drop), the
  tries and burns a frame opens kept on two lists of the machine; a
  closure's captured variables are collected in one allocation and its
  name is shared by every closure of that function; and the callbacks of
  a builtin (`xs.map(f)`, a sort key) reuse one set of the VM's registers
  that the interpreter keeps between them, instead of allocating three
  vectors per element. Machine instructions a call and its return: 1,200
  to 781 (the interpreter's: 951); making and calling a closure: 2,820 to
  2,310; a callback: 1,734 to 1,037. On cig's `bench/compute` the VM
  executes 23% fewer instructions on `fib`, 18% fewer on `closures`, 17%
  fewer on `lists` and 15% fewer on `trees`. A level of a builtin calling
  back into compiled code takes 3,744 bytes of native stack (was 3,824).
  Errors, their positions and the step and depth limits are unchanged.
- **Methods, string building and list and map building cost a fraction of
  what they did, on both engines (cig-script#235 tricks 6 and 7, #230 step
  4; `docs/BYTECODE.md`).** A method is found by its name with a `match`,
  not by scanning its type's table, and gets its receiver and arguments as
  they are, with no vector built for them (the tree-walker still builds one
  past three arguments); each method call in a compiled program remembers
  the method it found and calls it directly while the receiver's type
  stays the same, in a function with no captured variables, for a method
  that cannot call back into the script. A string built by interpolation,
  `+` or `join` is written into one buffer and made with one copy; numbers are
  written without the formatting machinery. On the VM, builtin calls that
  cannot call back into the script, interpolation, list and map literals,
  map stores and string `+` no longer leave its fast loop. Measured in
  machine instructions per operation (tree-walker, then VM, before and
  after): `"item-${i}"` 1,209 to 636 and 2,198 to 745; `xs.push(i)` 1,408
  to 638 and 1,741 to 425; `xs.len()` 630 to 418 and 947 to 271;
  `m.has("k")` 2,334 to 933 and 2,352 to 471; `m[key] = i` on the VM
  1,350 to 277; `[null, null]` on the VM 1,117 to 633; `{a: i, b: 2}` on
  the VM 2,788 to 2,153. On `bench/compute` the VM now executes fewer
  instructions than the tree-walker on `strings`, `regex-ish`, `maps`,
  `words` and `json`, and `strings` runs in 101M instructions instead of
  300M.

## 1.22.0 — 2026-11-14

The bytecode VM and its format: a compiled program can carry bytecode
(stage `b`) and run it on a register VM, through the same kernel as the
tree-walker and held to it instruction by instruction; the module's
layout 2, a verifier, and a start that verifies and loads a function the
first time it is entered. Programs move to payload format 2 (a record
and a table of hashed sections), and a program can take every argument
itself (`own_flags`). The tin packs small before-states and compresses
what it keeps. Fixes to `cig runs --verify`, `cig bench`, the vault's
update and the crash flusher (cig-compile#31, cig-compile#71,
cig-compile#8, #213, #215, #230).

- **A call costs no argument copy and no stack resize (cig-script#230
  step 3, cig-compile#31; `docs/BYTECODE.md`).** A callee's frame starts at
  the caller's `R(A+1)`: its parameters are the arguments where they are,
  and the register stack grows only when a frame needs more and is not
  shrunk on return. The format now says what a call leaves: after `call
  A, B, C` the registers past its result row hold nothing a run may read
  before writing it, and a cell there is gone. The verifier holds every
  module to it with a new rule, `read-before-write`, which follows every
  way a run can go, the tries included, and names the read, the register
  and the call. On cig's `bench/compute` the VM executes about 10% fewer
  instructions on `fib` and `dispatch`, 7% fewer on `trees` and
  `spectral` and 5% fewer on `closures`; `fib` goes from 0.97x to 1.10x
  the interpreter's speed.
- **A stage `b` program reads, verifies and loads a function the first time
  it enters it** (cig-script#230, cig-compile#71; `docs/BYTECODE.md`, "How
  the VM reads it"; `docs/PROGRAMS.md`). A start checks the whole module's
  hash, its head, string pool, directory and tree, every function's upvalues
  against its parent's counts, and reads, verifies and loads the top level;
  every other function is read, verified and loaded at its first call, before
  its first instruction runs. A function that does not verify is `E1050` at
  that call, an error of the run, so its burns roll back; none of its
  instructions run. Damage is still refused before anything runs (the hash
  covers every byte), and `CIG_VALIDATE=1` verifies every function at the
  start. A function's instructions are decoded once, for the verifier's rules
  and the loader together; a position is kept per line row instead of per
  instruction; prelude names and burn-op callees are found by lookup; the
  program is not taken apart on the way out. A compiled cig-orchestrator's
  `--version` went from 36.8 ms to 12.3 ms on the test laptop (the
  instructions it executes from 196M to 63M; the start before its first
  instruction from 30 ms to 7.4 ms), and its agent hook from 39.5 ms to
  15.4 ms. New: `cig_bytecode::Reader`,
  `verify_function`, `verify_upvalues`, `decode_table`, `vm::open`. Tests:
  `a_function_is_verified_when_it_is_first_entered` (`tests/programs.rs`),
  and in `crates/cig-bytecode/tests/layout.rs` the reader and the
  per-function verifier against `parse_module` and `verify_module` on 20,000
  mutated modules.

- **The bytecode module's layout 2: a directory of functions, read in
  place** (cig-compile#31, cig-compile#71; `docs/BYTECODE.md`, "File
  layout"). `FORMAT_VERSION` is 2. A module is now a head, a directory with
  one 80-byte entry per function in pre-order (its parent, its children,
  its counts, where its body and line rows are), the bodies with
  fixed-width tables and 4-aligned code words that are read where they
  lie, one string pool for every name and string constant, and the line
  rows in a trailing region as delta-coded varints that a start does not
  need. On cigo's module this takes 2,683,051 bytes to 1,587,575 (from
  2.9 to 1.7 times the script's size; the line rows from 1,578,456 bytes
  to 416,618), and parsing it takes about two thirds of the time. The
  parser checks every offset, length, count, padding byte and the tree
  against the one place the layout gives it, each refused by name
  (`BadOffset`, `BadPadding`, `BadVarint`, `BadTree`, and the earlier
  kinds), and builds the module without recursion; the parsed module
  keeps its shape, so the verifier and the VM are unchanged. A version 1
  module is refused (no release carried it). The format is not final
  until a release carries it. `disasm::describe_layout` prints a
  module's regions and directory. New tests in
  `crates/cig-bytecode/tests/layout.rs` (damage to the directory, the
  tree, the pool, the line region and the padding, each refused by the
  hash and, rehashed, by name; random and mutated bytes never panic).

- **The bytecode VM is about twice as fast as it was** (cig-compile#31 step 9,
  #230's steps 1 to 6 in part). Over the 25 programs of `bench/compute`, run in
  process against the tree-walker, the median moved from 0.37 to about 0.7 times
  the tree-walker's speed, and the instructions executed per run fell by about
  half (fib 1,102M to 541M, loop 1,187M to 328M, nbody 8,696M to 2,677M). `loop`
  now runs about 1.4 times as fast as the tree-walker, `nbody` about 1.55 times
  and `mandel` about 1.2 times; most other programs are still slower than the
  tree-walker. What changed: errors inside the VM are boxed, so a step moves a
  word instead of a whole diagnostic; the dispatch loop keeps its frame and
  function in hand and stays in it across calls and returns; the common cases
  of the hot instructions (moves, constants, arithmetic, comparisons, jumps,
  the step charge, the integer `for`, list and map reads and writes) run on
  registers by reference; a `steps` charge is one add; a call copies its
  arguments register to register; `getfield` and `setfield` keep the
  tree-walker's field cache per instruction; the fast path runs in a function
  of its own, so a builtin that calls back into the VM costs less stack than
  the tree-walker's. Every error keeps its code and position, the step budget
  stops on the same step, and burns still go through the one kernel entry.
- **`getindex` and `setindex` take their parts' positions from trailing `nop`s**
  (`docs/BYTECODE.md`): a wrong index type is raised at the index's position and
  a store into something that is neither a list nor a map at the object's, as
  the tree-walker raises them. Without the `nop`s nothing changes.
- **`CIG_VM_STATS=1`** prints the VM's instructions executed and time by opcode
  at the end of a run, in a build with the `bench-stats` feature only; a release
  does not read the variable.
- **A stage `b` start checks its bytecode once, by the module's own
  hash** (cig-compile#31; cig-compile's decision 0004, section 5). The run no longer
  hashes the whole `bytecode` section with the table's sha256 before
  `parse_module` hashes the same bytes with BLAKE3: on a 2.7 MB module
  that second hash was the largest single cost of a start. The module's
  header flags must now be zero (`bytecode header flags ... are not
  zero`, `E1050`); they were the only bytes of the section nothing
  checked. `CIG_VALIDATE=1` and `cigcompile verify` still check the
  table's sha256. New tests:
  `a_stage_b_start_checks_its_bytecode_by_the_modules_own_hash`,
  `every_changed_byte_of_a_module_is_refused_by_the_parser`,
  `a_header_flag_is_refused`.

- **A stage `b` program runs its bytecode on the VM** (cig-compile#31,
  step 4 of cig-compile's decision 0004). Its run reads the `bytecode`
  section, parses (the module's own BLAKE3), verifies and loads the
  module, and runs it through the same run as `cig run`: kernel, record,
  journal, plan, rollback, step budget, arguments, output and exit codes.
  A body, module, verifier or loader failure is `E1050` with the rule and
  `fn<i>+<pc>`, and nothing runs: the script is never run in its place.
  `--interp` runs the program's script on the tree-walker instead (no
  change on a stage `a` program). The `source` section is read only when
  used: `--interp`, `--chains`, `--light`'s list of chains, and an error
  that quotes its line; a damaged one leaves that error without its line
  and with a note (`E1050`), exit code unchanged. The run's record takes
  the script's sha256 from the program's record, so `cig runs` and
  `--unburn` see one program at either stage. `--light` answers as the
  tree-walker does: `chain.make` with C = 1 declares a top-level chain in
  the globals, and a top level that returns a map of its names declares
  them there (`docs/BYTECODE.md`). New tests:
  `a_program_with_damaged_bytecode_is_e1050`,
  `interp_fallback_gives_the_same_bytes`,
  `a_stage_b_burn_journals_plans_and_unburns_as_stage_a`,
  `a_stage_b_pack_runs_where_the_tree_walker_runs_it`,
  `max_steps_stops_a_stage_b_program_where_it_stops_the_tree_walker`,
  `a_stage_b_error_quotes_its_line_from_the_source_section`,
  `light_and_chains_answer_the_same_at_stage_b`,
  `the_top_level_declares_its_names_in_the_globals`.

- **Programs move to payload format 2: a record, a table of hashed
  sections, and a start that hashes only the head** (cig-compile#31,
  cig-compile#71, cig-compile#8, cig-compile#40; cig-compile's decision
  0004). `program::append2` writes
  the record (`format`, `name`, `file`, `sha256`, `cig`, `compiler`,
  `stage`, `opt`, `target`, `runtime_sha256`, and `own_flags` when set),
  the `source` section (raw DEFLATE from 4 KiB, stored below), any further
  sections, each body at a file offset that is a multiple of 16, a
  64-byte entry per section and a 56-byte `CIGPROG2` trailer whose
  sha256 covers the record and the table. `program::read` reads both
  formats and returns a `Loaded`; a format 2 start reads the trailer,
  the record and the table, whatever the script's size, and a body is
  read, checked against its table entry and decoded only when it is
  used. Every rule of the layout is refused with `E1050` and a message
  that names it: trailer fields and flags, record and table sizes, ids,
  order, bounds, overlap, alignment, padding, encodings, flag bits,
  sizes, a required section this cig does not read, a stage without its
  section. `--help`, `--explain` and `--cig-program` read no body; a run
  and `--chains` read `source`. `--cig-program` lists the new record keys
  and the section table, as text and with `--json`; a format 1 program
  prints what it did. `CIG_VALIDATE=1` checks every section before a
  start. Format 1 programs read and run as before, and `append` still
  writes them for one release. `E1050` names the section and table
  causes; `E1010` is registered for cigcompile (a script that cannot be
  a stage `b` program). New tests: `archive_tamper_refused`,
  `format_1_programs_still_run`, `an_unknown_required_section_is_refused`,
  `an_unknown_optional_section_is_skipped`,
  `the_head_is_all_a_start_hashes`, `a_damaged_format_2_program_never_panics`,
  one `rule_*` test per table rule, and format 2 cases of the cut,
  padding and signed-program tests.

- **`cig runs --verify` no longer says `ok` for a key or ledger it could
  not read** (#215). A load error was taken for "no ledger": a key file
  holding `garbage` gave `ok: 5 runs` and exit 0. It is now a problem
  with its cause, each journal is walked instead (a signed chain that
  cannot be checked without the key is counted and said, never passed),
  and the exit is non-zero. A key file that is there and is not a key has its own code,
  `E765`, naming the file and what is wrong with it (empty, its length,
  the first character that is not a hex digit), never what it holds; a
  missing key is said to be missing and verifying makes no new one; a
  well-formed other key stays `E764`. `cig runs <id> --verify` no longer
  passes a chain it could not check for want of the key, a ledger it
  could not read, a record that does not read, or a journal gone from
  under a record that saved its head; the fast path no longer takes a
  journal it cannot read for one with no chain.

- **`cig bench suite.toml` runs a manifest named without a folder.** The
  manifest's folder came out as the empty path, which became every case's
  working directory, and each case stopped with "could not start". It is
  the working directory now. Test:
  `bench_a_manifest_named_without_a_folder_runs`.

- **Small before-states are packed, and the tin compresses what it
  keeps** (#147). A native op's before-state under 16 KiB is a record in
  a pack (`tin/packs/<id[..2]>/<id>`, one file per cig process, records
  front to back, each with a checked header) instead of an object file
  and a disk block of its own; an unburn reads a pack once and restores
  every object in it from memory, hash-checked. A record cut short by a
  killed cig is at the end of its pack and named by no journal line: the
  walk stops there. Objects, chunks and pack records are kept as one zstd
  frame (level 3) where that saves at least a tenth (`<sha256>.zst` in
  `tin/objects`), and as they are where it does not; every name is still
  the hash of the uncompressed bytes, so dedup, `cig tin verify`, `gc`,
  parcels and the vault agree. A run lists its packs in
  `runs/<id>/tin.packs`; `gc` removes a pack whole once no run lists or
  names it. `cig tin du` reports `packs` and `packed`. Old runs, plain
  objects and `snapshots/` folders restore as before. New tests:
  `small_snapshots_pack_into_one_file`,
  `a_damaged_pack_record_is_refused_and_the_rest_restore`,
  `a_text_snapshot_costs_at_most_0_3_bytes_per_byte`,
  `a_damaged_compressed_object_is_refused`.
- **A compiled program can take every argument itself: `own_flags: true`
  in the `pack`** (cig-compile#8). A `pack` may carry an option beside its
  roots, in any order (`pack { ".", own_flags: true }`); the one option is
  `own_flags`, a fact about the program a compiler makes from the script.
  A program whose record carries it gives its whole command line to its
  script, flags included, so `tool --version` reaches the script where it
  was refused (`E1052`); it takes no run flags, from its command line or
  from anywhere else. `cig run` ignores the option. An option cig does not
  know, one given twice, or a value that is not the literal `true` or
  `false` is `E766`. A pack with only options declares no scope and the
  kernel is never told of one; a pack with a root fences as before.
  `syntax::ast::Program::own_flags()` tells a compiler whether a script
  asks for it. Format 1 programs and programs without the key start as
  before. Tests: `a_program_with_own_flags_gets_every_argument`,
  `an_old_program_keeps_its_bytes`,
  `a_rootless_pack_in_a_program_writes_where_no_pack_writes`,
  `a_pack_option_is_checked_where_it_is_written`,
  `a_rootless_pack_declares_no_scope`,
  `a_pack_with_roots_fences_the_same_with_the_option`.
- **`cig tin vault update` waits for the restarted vault to answer**. The
  service is `Type=simple`, so systemd calls it active as soon as
  `ExecStart` has forked; the socket appears a moment later. `update`
  now polls `/run/cig-vault/vault.sock` (`/var/run/cig-vault/vault.sock`
  on macOS) up to 10 seconds through the same client the next caller
  would use, and reports `E724 the vault refused or did not answer` on
  timeout. Covered by the attack suite's
  `vault_admin::the_vault_installs_collects_updates_and_uninstalls`;
  the test also tidies the vault behind itself (`cig-vault.service` and
  the two sudoers drop-ins) when it fails part-way.
- **The detached crash flusher holds nothing the parent needs**. On
  Unix, `spawn_flush` marks every inherited descriptor above stderr
  close-on-exec in the child's `pre_exec` (`close_range` with
  `CLOSE_RANGE_CLOEXEC`, or a per-fd `fcntl` fallback), so a lock
  file, a jobserver pipe, or a CI runner's pipe does not travel with
  it; on Windows the stdio streams go to null and no other handle is
  inheritable by default. The flusher also carries a 60 second hard
  deadline on itself (`CIG_FLUSH_DEADLINE_SECS`, written by
  `spawn_flush`), so a stall in `gh`, `curl` or the tracker cannot
  keep it alive past its run. New test:
  `a_detached_flush_closes_the_pipes_it_inherited`.
- **The runs index knows when the folder changed outside it, on
  Windows too**. The index's "nothing added or removed" signal was the
  runs folder's mtime and its hard-link count; on Windows (NTFS on the
  `windows-11-arm` runner) the directory's `LastWriteTime` is not
  updated reliably when a child is added, so a run an older cig wrote
  into the folder without the index could be missed. The signal now
  carries the folder's entry count on non-Unix in place of nlink, and
  the folder-added check works on every platform. Catches
  `burn::runs::tests::run_start_is_constant_in_history` on
  `windows-latest` and `windows-11-arm`; carton 0.2.0 row 1.
- **`cig-bytecode`, the stage-B bytecode format** (cig-compile#31). A
  new workspace crate that defines the register bytecode CigScript's
  stage-B VM will run and CigCompile will lower to: the module
  format, a versioned binary serialization, a non-panicking parser
  and a verifier that makes a module safe to run with no further
  checks. Nothing in the tree executes this bytecode yet; the format
  contract is `docs/BYTECODE.md`. The error registry's `E1050`
  entry gains a bytecode-verify cause.
- **The bytecode format closes its burn gaps** (cig-compile#31, format
  version 1). A burn region's label is none, a string constant or a
  register: the region table gains a label-kind byte (six bytes an
  entry), and `burn.enter` reads a register label when it runs, so a
  computed label (`burn (s, name) { }`) lowers; a label that is not a
  string is the tree-walker's own error, from one function both engines
  call. The verifier's burn balance follows the region rows instead of
  counting `burn.enter` and `burn.leave` in order (`burn-unbalanced`
  names the rule: `rows-interleave`, `row-without-enter`,
  `row-falls-out`, `enter-outside-row`, `leave-outside-row`,
  `jump-into-row`), so a burn left by a jump needs no `burn.enter` after
  it. `burn.enter`'s class is checked against its region's
  (`burn-class-mismatch`, now the verifier's) and is no longer read as a
  register, so a one-register function may hold an unlit burn;
  `comp.enter`'s operands are a register and two string constants the
  verifier checks. The disassembler prints `burn.enter`, `chain.make`
  and `comp.enter` with their operands, and a region's label. Tests:
  `cargo test -p cig-bytecode --test burns`, and in `cargo test --lib
  vm::` `a_computed_label_agrees_with_the_interpreter`,
  `one_burn_entered_twice_takes_each_turns_label` and
  `a_burn_left_by_a_jump_runs_with_nothing_after_the_jump`.
- **The bytecode VM runs burns, compensations, `pack` and chains**
  (cig-compile#31, stage B). `burn.enter`, `burn.op`, `burn.leave`,
  `comp.enter`, `comp.leave`, `pack` and `chain.make` run, so every
  instruction of the format does (`vm::NOT_BUILT` is empty). A burn opens
  and closes through the tree-walker's own burn entry, now functions
  both engines call (`Interp::burn_open`, `compensate_open`,
  `compensate_close`, `burn_close`, `record_compensation`); a `burn.op`
  calls its builtin through the interpreter's builtin call, so the
  kernel gets the same op, plan, dry run and journal line. An error
  leaving a burn closes it before a try outside it sees the error, and
  `try.leave`, `ret` and `exit()` close burns as the tree-walker's
  `break`, `snuff` and `exit()` do. `pack` checks its roots and refuses
  a misplaced `pack` with the checker's own `E753`s; `chain.make` builds
  the chain `light` runs. Loading refuses a `burn.op` callee that is not
  a builtin of its kind and a region label that is not a string
  (`E1050`). The burn-op kinds gain `layer_apply` and `layer_discard`.
  Tests: `cargo test --lib vm::`, among them
  `burns_agree_with_the_interpreter`, `burns_go_through_one_kernel_entry`,
  `pack_is_once_and_before_any_burn`,
  `chains_run_through_the_kernels_runner` and
  `the_step_budget_stops_on_the_same_line_across_a_burn`.
- **The bytecode VM runs `try`, `cough` and prelude values**
  (cig-compile#31, stage B). `try.enter`, `try.leave` and `throw` run
  `try`/`ashtray`/`finally` and `cough` by the tree-walker's rules: an
  error raised by an instruction, a builtin, a callee or a callback is
  offered to the open tries, innermost first, out through the callers;
  a catch takes any error unless `exit()` was asked for; a finally runs
  on every way out (the end of the block, an error, `break`, `continue`,
  `snuff`) and its own error or jump replaces what was pending; the
  step budget's `E515` can be caught and the next step raises it again.
  An error keeps the position it was raised at through all of it, as
  in the tree-walker. A new instruction, `loadg` (opcode `0x06`), loads
  a builtin, a module or `args` by name from the interpreter's own
  prelude (`roll f = len`); loading refuses a name the prelude does not
  have with `E1050`. `try.leave` reads its `A` operand (nonzero: drop
  what the finally had pending), and the `uncharged-cycle` rule now
  sees that a charging `steps` inside a try's range can raise to its
  catch. Tests: `cargo test --lib vm::` (among them
  `try_catch_finally_agree_with_the_interpreter`,
  `the_step_budget_can_be_caught_and_comes_back`,
  `backtraces_match_the_interpreters` and
  `a_prelude_value_loads_by_name`) and `cargo test -p cig-bytecode`
  (`a_handler_back_to_a_charge_in_its_own_range_is_refused`,
  `loadg_and_the_try_instructions_round_trip`).
- **The bytecode VM runs output, loops over data, lists and maps, method
  calls and closures** (cig-compile#31, stage B). `exhale` and string
  interpolation write through the interpreter's own writer, so the
  bytes are the tree-walker's; `forprep`/`forloop` run `for i in a..b`
  and `iterprep`/`iternext` walk the interpreter's snapshot of a list,
  a map's keys or a string's characters; `newlist`, `newmap`,
  `appendlist`, `insertmap`, `getfield`, `setfield`, `getindex`,
  `setindex` and `callm` are the interpreter's own access, store and
  method call, with its errors. Closures capture through cells, one
  per loop turn where the tree-walker makes a scope per turn, and a
  compiled function is a value like any other: a builtin's callback
  (`xs.map(f)`, a sort key) and the tree-walker call it, with the same
  arity and depth errors. The verifier gains a rule,
  `uncharged-cycle`: a cycle in a function's control flow must pass a
  `steps` that charges the step budget, so bytecode cannot spin past
  `--max-steps`. Only `try`, the burn instructions, `pack` and
  `chain.make` are left to build. Tests: `cargo test --lib vm::`
  (among them `exhale_writes_the_interpreters_bytes`,
  `a_loop_over_data_visits_what_the_interpreter_visits`,
  `closures_capture_per_iteration`,
  `a_builtin_calls_back_a_compiled_function` and
  `the_vm_and_the_interpreter_agree_on_every_data_operation`) and
  `cargo test -p cig-bytecode` (`a_cycle_with_no_charged_step_is_refused`).
- **The bytecode VM's core** (cig-compile#31, stage B). `src/vm/` runs
  a verified bytecode module: moves and constants, arithmetic,
  comparison and logic, jumps and the fused compare-and-jumps, calls
  of functions with no captured values, builtin calls by catalogue
  index, tail calls, the step budget and error positions from each
  function's line table. Every operator, builtin call, step and depth
  check goes through the interpreter's own code (the operators now
  live in `interp::ops`, which the tree-walker calls too), so a
  program stops on the same step, with the same code, message and
  line, under both. `cig_bytecode::verify_module` now returns a
  `Verified` wrapper, the only thing the VM loads; loading refuses an
  unknown builtin index or burn-op kind with `E1050`. The
  instructions of later packages stop with an internal error that
  names them. Nothing runs a program on the VM yet: the lowering and
  the payload that carries bytecode come later. Tests:
  `cargo test --lib vm::`, among them
  `the_vm_and_the_interpreter_agree_on_every_operator`,
  `the_step_budget_stops_at_the_same_step` and
  `a_verified_module_never_panics`.
  The library re-exports the bytecode crate as `cigscript::cig_bytecode`,
  so a compiler builds modules with the copy of the crate the VM loads.
- **A short program's heap is in small pages again** (cig-compile#30; carton 0.2.0 rows 9 and
  10). mimalloc 3, as 1.21.0 linked it, reserved a 1 GiB arena at the first allocation and
  asked for all of it to be backed with 2 MiB pages. A short program touches a few hundred KB
  spread over its first 6 MB, so on a kernel whose transparent huge pages are `madvise`
  (Ubuntu) or `always` (Debian, Arch) it zeroed and kept four 2 MiB pages: a compiled hello
  peaked at 13.9 MB (5.2 MB on 1.20.0) and its own start took about 0.7 ms longer. The release
  binaries now map that arena themselves before `main`, its first 8 MiB in 4 KiB pages and the
  rest in 2 MiB pages, and give it to mimalloc only then; mimalloc's page map is mapped while
  transparent huge pages are off for the process, and they are back on before `main`, so a
  hop's processes have them as under any other parent. What it costs: a script whose working
  set lives in those first 8 MiB runs in 4 KiB pages, 3 to 8% slower than on 1.21.0 (`strings`,
  `maps`, `words`, `regex-ish`, `fib` on an i5-8265U), still 40 to 80% faster than on 1.20.0; one
  that grows past them (`json`) is within 3%. Compiled start-up, dry run: hello 0.79 ms on
  1.20.0, 1.62 on 1.21.0, 1.05 now (Linux 6.17, THP `madvise`). Peaks (dry run): hello 6.5 MB,
  `lists` 17.0, `maps` 16.1, `json` 63.7 (1.21.0: 13.4 / 23.8 / 21.8 / 67.0). Only musl builds
  change; every other target keeps its system allocator. `tests/heap_pages.rs` has
  `the_heaps_head_is_in_small_pages`, `a_hop_keeps_transparent_huge_pages` and
  `a_hello_peaks_within_its_memory_budget` (9 MiB); like `mmap_gate` they run on a musl build or
  on `CIG_MMAP_BIN`.
  The arena is taken over on 64-bit musl builds only, and not at all on a
  kernel that refuses to overcommit (`vm.overcommit_memory = 2`), where a
  writable mapping is charged in full when it is made: there mimalloc keeps
  its own way of committing as the heap grows.

## 1.21.0 — 2026-11-12

The burn kernel's throughput, the box's watch with decoys and
`pass_reads`, a faster tree-walker, cig bench's whole toolkit, the
whole-tin parcel and the vault, the move to FSL-1.1-ALv2, and cig
handing install, update, uninstall and crash reports over to
`ciginstaller` (#105, #106, #141, #145, #146, #147, #148, #149, #179,
#184).

- **Burn kernel throughput: native snapshots in the tin, a group sync, opt-in compressed journals** (#147).
  An overwrite's before-state now goes into the tin as a hop's does: files under 2 MiB as one whole-file object named by its hash; files 2 MiB and above as content-defined chunks under a recipe, deduplicated. The threshold rose from 64 KiB to 2 MiB because the bench measured chunking below that as pure overhead (one or a few chunks per file, a recipe per entry, two opens per restore against one for a whole object) on workloads where the overwrites were new bytes. Runs written before still unburn: `materialize` reads both forms. The flushes of these snapshots are grouped (64 snapshots or 10 ms, and before a process runs, the run record, and close) while the journal's own sync stays per line; `CIG_SNAPSHOT_SYNC=op` restores the per-op flush. A finished run's journal stays as `runs/<id>/journal.jsonl` (the documented layout); `CIG_JOURNAL_ZST=on` stores it compressed as `journal.jsonl.zst`, and the chain is checked through the stream either way. An unburn's "restored" markers are now written in one batch and synced once at the end (the restore they describe already happened); a crash between an unflushed marker and the sync redoes the restore on the next unburn and never writes wrong bytes. The chunked restore path's `fsync` became `fdatasync` (the file is freshly created, so the size metadata is flushed with the data), and the chunk hash on restore folds into the whole-file hash check in the same pass instead of being done twice. New crates: `zstd`, `zstd-safe`, `zstd-sys` (BSD-3-Clause, with the zstd library the last builds from C source) and `jobserver` (Apache-2.0 OR MIT); THIRD-PARTY-NOTICES.md is regenerated. Also fixed: loading a journal, marking entries restored and checking a run before an unburn each walked every entry per entry (quadratic in the run's length).
  Measured (release build without LTO, ext4 on a shared machine at load 3-4; interleaved against 1.20.0, best of 5): overwrite 200 x 64 KB 215 ms to 134 ms, 50 x 1 MB 146 ms to 133 ms; unburn 200 x 64 KB 142 ms to 56 ms (2.5x faster than main), 50 x 1 MB 118 ms to 108 ms (within noise of main); unburn/burn ratio 0.42 on 200 x 64 KB, 0.85 on 50 x 1 MB; journal bytes per op on a finished run 348 (unchanged on disk; `CIG_JOURNAL_ZST=on` brings it to 53-57); run folder for 50 x 1 MB 102 MB to 52 MB. Not met in this first part of #147: overwrite under 100 ms for 200 x 64 KB and 50 x 1 MB, unburn at most 0.7 of the burn on 50 x 1 MB (the 200 x 64 KB row meets it), small objects packed per run, chunks compressed, reflink before-states. Tests: `native_snapshots_dedupe_in_the_tin`, `old_snapshot_folders_still_unburn`, `compressed_journals_verify`, `kill_at_every_op_rolls_back_exactly`, `parallel_unburn_keeps_per_path_order`, `the_stress_test_rolls_back_bit_for_bit`, `a_missing_or_short_snapshot_is_refused_with_e703_never_restored_wrong`, `snapshot_sync_op_still_works`.
- **Decoys and `pass_reads` for the box** (#106 step 4). `box: { decoys:
  ["~/.ssh/id_ed25519", "~/.aws/credentials", "~/.npmrc"] }` names
  credential paths the box should fake. For every resolved path the
  run's scratch holds a realistic fake (shaped by basename — OpenSSH
  key skeleton, AWS credentials, `_authToken` line, KEY=value env —
  carrying a marker read from `getrandom(2)`, 0700 directory and
  0400 files). The box bind-mounts the fake read-only over the real
  path in its own mount namespace, carrying the source mount's
  locked flags (`MS_NODEV`, `MS_NOSUID`, `MS_NOEXEC`, `MS_NOATIME`
  and friends) plus `MS_NOSUID|MS_NODEV|MS_NOEXEC`; a failed remount
  refuses the hop (a writable decoy is not a boundary). Same
  retry-on-ENOENT logic as the covers; a path missing at mount time
  is skipped. **The mount is the boundary:** the real file is
  unreachable by any route in the box — a symlink, an `openat` with
  a dirfd of the parent, a `/proc/self/root/<path>` walk, the legacy
  `open` syscall — because the inode at the path is the decoy's. The
  real file is never bound anywhere in the box. Plan-time resolver:
  `..` is refused, a symlinked directory component is refused, paths
  outside the caller's `HOME` and the pack roots are refused, a
  directory target is refused ("decoys are files"), and a path named
  by both `decoys` and `pass_reads` is refused — every case lands in
  the run's `why` with a specific reason rather than a silent drop.
  The watch supervisor still sees every open and writes `E773` for a
  decoy read; a decoy hit on a write open (`O_WRONLY`/`O_RDWR`/
  `O_CREAT`/`O_TRUNC`) or an `O_DIRECTORY`/`O_PATH` open CONTINUEs
  and the mount answers `EROFS` or the decoy's inode as the kernel
  would, so `npm login` keeps writing into the hop's layer rather
  than EBADF-ing. `box: { pass_reads: { "~/.npmrc": "/usr/bin/npm" }
  }` keeps one program (resolved to `/proc/<pid>/exe` at
  notification time, with ` (deleted)` stripped) able to read the
  real file: the supervisor opens it from cig's side of the mount
  namespace boundary and hands it through `SECCOMP_IOCTL_NOTIF_ADDFD`
  with `SEND` (Linux 5.14+, atomic). Every other reader sees the
  decoy through the mount and the supervisor records `E775`.
  `pass_reads` is refused at plan time on a kernel older than 5.14,
  on the ptrace fallback (`CIG_WATCH_ROUTE=ptrace`), on a program
  that is not on PATH or that canonicalises to a multicall binary
  (busybox, toybox, which are shared across applets and so cannot
  identify "the npm program"). The program is canonicalised at plan
  time so merged-usr symlinks resolve to the one file the
  supervisor sees. `IOCTL_NOTIF_ID_VALID` is re-run after the memory
  reads and immediately before `ADDFD`. On any ADDFD refusal the
  supervisor CONTINUEs: the mount still serves the decoy, no `EPERM`
  path remains. Off Linux `decoys` and `pass_reads` are refused where
  `box:` is parsed, the same way `watch` is. The watch widens to
  `Reads` whenever `decoys` or `pass_reads` is non-empty, even
  without `watch: true`, so every open round-trips to the supervisor
  under a decoy hop (tune hops accordingly; it is for seeing, not
  performance). New codes: `E773` (a decoy was read), `E774`
  (planned: a decoy marker was written out), `E775` (a passed
  credential read by the wrong program).
- **`cig doctor` names the box's watch primitive** (#106 step 3). A new
  row `box-watch` tries, in a forked child, a seccomp(2) filter with the
  `NEW_LISTENER` flag for the fast route and a `ptrace` seize on a
  throwaway child for the slower one, so the row names which route this
  machine has. Where neither is available `box: { watch: true }` is
  refused (`E777`); the row says so. The cache key widens to
  `box-primitives-watch` so a run on an older cache does not hide the
  new row.
- **`box: { watch: true }` is refused up front off Linux.** The watch
  is `seccomp(2)`'s user notification, which Linux owns; on macOS and
  Windows asking for it (`watch: true` or `watch: "reads"`) now refuses
  at `box:` parse, with `the watch is Linux's seccomp`, before the box
  is built. `watch: false` is unchanged everywhere.
- **The watch is free for unwatched calls, measured.** A new unit test
  in `src/burn/watch.rs`, `the_watch_costs_nothing_for_unwatched_calls`,
  runs a tiny classic-BPF interpreter over the `Mode::Calls` filter and
  asserts every syscall outside the watched set (getpid, close, read,
  write, gettid, clock_gettime, nanosleep, futex, mmap, mprotect, dup,
  pipe2, poll, lseek, exit, exit_group, sendto with no address) is
  `SECCOMP_RET_ALLOW`. The filter's cost for an ordinary call is one
  instruction run, not a round trip to the supervisor.
- **A hop over 10,000 unchanged files costs 91 ms, not 228** (#148, the 100 ms
  target). With `hop_statcache on` the hop asked the file system about each file
  six times; it now asks twice, once for each scan. The scan keeps the inode and
  ctime of every file it reads, so the stat cache and the check after the hop
  use the scan's own `lstat`; the tin's objects are checked by listing the
  directories the hits fall in (512 hits or more) instead of one `stat` each;
  and two scans that agree on every stat tuple, with nothing inside the racy
  margin, prove no file was written to, so the per-file hash check after the hop
  is not run. `statx` calls per hop: 60,775 to 20,777 (best of 7, 16 cores:
  228 ms to 91 ms at load 5, 223 to 101 ms at load 10; with `hop_watch on`,
  145 to 87 ms at load 6-7). The journal,
  the objects and the restore are the same bytes: the same three hops over a
  tree gave journals equal entry for entry. Tests:
  `an_unchanged_hop_asks_each_file_once_per_scan` (counts questions, not time),
  `the_object_index_answers_as_object_for_does`,
  `same_stat_proves_a_quiet_tree_and_nothing_else`. `docs/HOPS.md` says what
  makes an unchanged hop cheap.
- **The tin's tests carry the names the issue gave them, and `box_hide_keyring` exists** (#105).
  Every row of the issue's Tests table is now a test of that name, in
  `tests/cli.rs` or `tests/attack/`. Renamed, behavior unchanged:
  `cig_inside_a_boxed_hop_records_its_run_and_unburns_with_the_parent`,
  `a_recomputed_chain_does_not_verify`, `a_cut_short_journal_is_caught`,
  `an_older_journal_is_caught`, `no_report_or_log_contains_the_key`. New:
  `a_boxed_hop_cannot_write_the_tin` and `a_guarded_unboxed_hop_cannot_write_the_tin`
  (a hop overwrites, deletes and removes what it can reach; not a byte of the
  tin changes and the rollbacks still restore), `a_boxed_hop_cannot_see_the_key`,
  `a_poisoned_inbox_is_dropped` (an object in a child run's inbox that does not
  hash to its name), `the_key_is_not_in_the_tin` (a copy of the tin holds no
  key and opens nothing), `an_exported_key_opens_a_restored_backup`,
  `rekey_keeps_every_run_restorable` (three runs, newest first),
  `a_parcel_is_resigned_on_import` and `a_pinned_version_reads_its_own_runs`.
  The setting `box_hide_keyring` (off by default) is new: on, a guarded or boxed
  hop gets no session bus even when the key is in a file (with the key in the
  keyring the bus was always cut). docs/BURN.md gains the settings table, with
  a test that every setting in it is a `cig config` key; `key_reminder`,
  `journal_sign` and `verify_sample` each have a test that they take effect.
  SECURITY.md and docs/BURN.md no longer say the vault's installer is not
  shipped, and say plainly that the macOS launchd install has not been run on
  a Mac.
- **A faster tree-walker, steps T3 and T4 of #146.** Calls and loop turns take
  their scope from a free list and the arguments go straight into the callee's
  frame: no allocation per call in steady state (a counting allocator over
  `fib` and a loop with a call: 0, from 3). A block that declares nothing makes
  no scope (the checker counts it the same way, so resolved names stay
  right). Two ints or two floats take a fused path ahead of the general
  operator, still raising E502/E503 from the general one. A read or write of
  `m.k` remembers where the key was last found and trusts it only when the
  key there is the same, so a map that loses or gains keys answers as before.
  The statement and expression evaluators keep their rare cases out of line,
  which shrinks the frame every node pays for. Measured on a shared machine,
  minimum of five interleaved rounds, release builds: glibc `loop` 119 -> 90 ms,
  `fib` 112 -> 84, `nbody` 857 -> 560, `fannkuch` 512 -> 386; musl `loop` 128 -> 91,
  `fib` 107 -> 115, `nbody` 944 -> 616, `fannkuch` 545 -> 414. Over the twelve
  programs with a CPython twin, the median against CPython went from 1.92x to
  1.55x (glibc) and 2.46x to 1.86x (musl). Output, errors, step counts and
  the budget's stopping line are unchanged: `tests/steps.rs`, `tests/walker.rs`
  and the new `tests/differential.rs` (the real 1.15.1 release, by SHA-256)
  hold them. #146's targets for `loop`, `fib`, `nbody` and `fannkuch` are not
  yet met; `benches/profiles/` says where the time is.
- **`cig bench --profile`, `--diff`, `--keep` and `--repeat-until-slow`**
  (#179 step 8). `--profile` takes one extra run under `perf record -F 999 -g`
  and draws a flamegraph SVG into `.cig-bench/profiles/<case>.svg` (the five
  hottest frames in the table, `debug.profile` in `--json`); where perf is not
  installed or not allowed it says `not measured: perf is not available here`
  and why, and there is no second sampler. `--diff NAME` sets this run's phases,
  counters and syscalls against a baseline's, most changed first (save the
  baseline with `--save NAME --timings --stats --syscalls`: a saved case now
  carries its `insight`). `--keep` leaves the isolated homes and work folders and
  prints where, and how to rerun a case by hand. `--repeat-until-slow` reruns a
  case under perf (or with its phases) until a run is over p90 x 1.5 and keeps
  that run's profile. Tests: `profile_draws_a_flamegraph_from_perf`,
  `profile_without_perf_says_so_and_builds_no_second_sampler`,
  `diff_sets_two_runs_side_by_side_most_changed_first`,
  `keep_leaves_the_isolated_home_and_says_where`,
  `repeat_until_slow_keeps_the_slow_runs_profile`,
  `repeat_until_slow_without_perf_keeps_the_phases`; #179's tests table is
  now there by name (`wrong_output_gets_no_time_and_fails`,
  `isolated_home_leaves_nothing` which also checks the user's cig and
  orchestrator state and keys byte for byte, `watch_reruns_on_change`,
  `watch_plain_is_line_based`, `against_a_release_checks_its_sha256`,
  `manifest_schema_is_versioned`).

- **Benchmark gates and the nightly filesystem matrix** (#145). A case's `gate`
  key (`correctness`, `regression`, `disk`, `start-up`) and `cig bench --gate
  LIST` (or `all`): every gate is evaluated and printed, and the exit is 1 only
  for the gates named. `regression` is a case more than 5% slower than the
  baseline (significantly) or the set's geometric mean more than 2% slower
  (`--against`); `disk` is bytes on disk per byte burned more than 10% above the
  case's `reference` (what main stores); `start-up` is a median over the case's
  `budget` (hello 5 ms; a new `burn one write` case, 7 ms). CI fails a pull
  request on `--gate correctness,disk` and prints the timing gates (#153). The
  `bench-nightly.yml` workflow runs the whole suite on ext4, btrfs and XFS
  (loop devices formatted on the runner), APFS and NTFS (the runners' own
  disks), and appends to `history/cig.<series>.jsonl` on `bench-history`
  (`cig bench history --series btrfs`). Tests: `the_regression_gate_trips`,
  `disk_and_start_up_gates_fail_only_when_named`,
  `cigs_own_suite_declares_its_gates`, `ci_gates_and_the_nightly_matrix_are_wired`;
  `every_benchmark_matches_its_expect_file`,
  `kernel_benchmarks_restore_exact_bytes` and `disk_per_byte_is_reported` cover
  the rest of #145's table.
- **`cig runs adopt <dir>`: undo an installer update with `cig unburn`** (cig-installer#7). A committed `ciginstaller` transaction (`<home>/installer/txn/<id>`) becomes a run: each saved file is checked against its recorded sha256, every path is confined to the installer home the folder names, the snapshots go into the tin, the journal is written in cig's format (chained and signed), and its head goes into the ledger as an `origin` line. The ordinary `cig unburn <id>` then puts the home back byte for byte: mkdir, link, move, write, block and delete, and the `shim-index` flip as a write of the saved index. An open, cut-off or rolled-back transaction is `E716`, a changed or missing saved file `E717`, a path outside the home (or through a link, or with `..`) `E718`, a folder that is not a readable transaction `E719`. Store objects are left (they may be in use). Adopting twice is one run. `docs/BURN.md` has the section; tests in `tests/foreign.rs`.
- **Listing runs no longer starts a process for every run that died** (cigo#119).
  A run left `running` by a process that is gone is now told to be
  `interrupted` once and the verdict is kept in the run index, where it was
  asked again for each such run on every `cig runs`, `cig unburn <id>` and
  `cig report <id>`; and the process is asked once, not twice. On Windows a
  process id the kernel says does not exist (`OpenProcess` fails with
  `ERROR_INVALID_PARAMETER`) is a dead run at once, without a PowerShell and
  a `tasklist` to confirm it. The suite of cig-orchestrator spent 642 of its
  896 seconds on Windows in eight tests that list runs.
- **A box says which cover failed, and skips one whose target is gone.** The box covers the session bus sockets with /dev/null. A refusal now names the path and the errno (`covering a way to the key refused: /run/user/1000/bus (errno 2)`), never a bare `Operation not supported`. After any failed bind the target is looked at again: if it, or the folder it sat in, is gone (a login session's runtime folder when its last session ends), there is nothing left to hide and it is skipped; a path made again is bound again, a few times; one that still exists and cannot be covered refuses as before. The regression test now also removes the runtime folder itself.

- **A box no longer refuses a hop because a path it covers has gone.** The box covers the session bus sockets in the runtime folder with /dev/null; when a login session ended between the plan and the mount (other work on the machine), the bind failed with ENOENT and the hop was refused (`covering a way to the key refused`, seen as `could not start: Operation not supported`). A cover whose target is gone has nothing left to hide, so it is skipped. Test: `contained_boxes_run_together_while_a_cover_path_comes_and_goes`.

- **`cig bench --timings`, `--stats` and `--syscalls`, the timings line format,
  `cig run --timings` and `--stats`** (#179 step 4). A product writes where its
  time went to the descriptor named by `CIG_TIMINGS_FD`, one JSON line per phase
  (`{"v":1,"product":"cig","phase":"check","ms":0.412}`; counters go to
  `CIG_STATS_FD` as `{"v":1,"product":"cig","counter":"allocs","value":N}`),
  and `cig bench --timings` shows each case's phases beside its wall time with
  what is left over as `other`, so the breakdown adds up to the wall time of the
  run it came from; phases that pass the wall by over 5% are flagged. cig writes
  `start`, `lower`, `check`, `begin`, `run`, `burn` and `retain` when asked
  (`cig run --timings[=FD]`, or the variable); with neither it reads no clock and
  writes nothing. `--stats` reads allocation counts and bytes from a cig built
  with `--features bench-stats` (a counting allocator, off in releases) and says
  `not measured: built without the bench-stats feature` otherwise;
  `cig run --stats[=FD]` says so on stderr. `--syscalls` counts every syscall in
  one untimed run under `strace -c` (Linux; `not measured` with the reason
  elsewhere), lists the top ten by time and flags an mmap/munmap thrash: at least
  100 pairs and over 1,000 a second of the case's median (#153). All reported,
  never gated. Tests: `bench_timings_add_up_to_the_wall_with_other`,
  `bench_timings_and_stats_read_cig_itself`, `cig_run_writes_its_phases_when_asked_and_only_then`,
  `syscalls_flags_thrash`, `syscalls_flags_a_real_mmap_loop`.
- **`cig bench --family`, `--with` and `--matrix`** (#179 step 7). `--family` runs
  every product's suite (cig, cigo, cigcompile, cigar, ciginstaller) found through
  `--product NAME=PATH`, `~/.config/cigscript/bench-family.toml` or the installed
  layout, in one report. `--with cigo@<path>` or `cig@1.16.0` swaps one product's
  binary (a cig release is fetched and its sha256 checked first): every
  product's binary goes first on the `PATH` of each command a suite runs, so
  cigo's suite finds the cig it is meant to. `--matrix cig=1.16.0,1.18.0` runs
  every suite once per value and prints a column each. Tests:
  `family_with_swaps_one_product`, `family_matrix_has_a_column_per_value`,
  `family_finds_installed_products_by_the_installers_layout`.
- **The reusable benchmark workflow and `cig bench history`** (#179 step 6).
  `.github/workflows/bench.yml` (`workflow_call`) runs the fast groups on a pull
  request, A/B against the base on the same runner, and comments the table; the
  nightly runs the whole suite and appends one JSON line to
  `history/<product>.jsonl` on a `bench-history` branch. A wrong answer fails a
  run; a timing never does. `cig bench history [CASE]` prints a case's medians as
  a sparkline and a table, marking a change across machines. Test:
  `bench_history_reads_a_file_and_the_branch`.

- **cig's own benchmark suite and the kernel measures** (#179 step 5, #145).
  `bench/bench.toml` (`format = 1`) holds the start-up and compute programs of
  cigcompile's set, each with its `.expect` file, and a kernel set: burn and
  unburn of a small and a big tree, an overwrite and a restore of a 32 MiB file
  (checked byte for byte by hash), and a hop over 2,000 unchanged files. New
  `measure` kinds, reported next to the time and never gated (#153): `tin-growth`
  (bytes added under the tin per run), `file:<path>` (a file's size after the
  run), `disk-per-byte` (bytes added on disk per byte burned) and `fsyncs-per-op`
  (sync calls per operation, counted from the kernel's syscall events through
  `strace` in one untimed run, `not measured` where that cannot be done). A
  case gains `burned`, `ops`, its own `per`, an `after` command checked
  against `expect.after_stdout`, and a `before` that may be a list. `cig bench
  <manifest>` takes the manifest as its argument. `--json` carries
  `outcome.metrics`; the plain and Markdown tables print them under the timings.
  Tests: `every_benchmark_matches_its_expect_file`,
  `kernel_benchmarks_restore_exact_bytes`, `disk_per_byte_is_reported`.
- **`cig tin parcel` and `cig tin unparcel` (#141): the whole tin as a verifiable,
  incremental backup.** One parcel holds every live run's record and journal,
  the objects their before-states need, the ledger and its head, and a SHA-256
  manifest that names its parent. `--since <parcel>` carries only the objects the
  parent lacks; `--git [<ref>]` (opt-in) writes an orphan commit under
  `refs/cig/backup/<ref>` with sealed objects still sealed. `unparcel` verifies
  every file, journal chain and the ledger chain before it writes anything,
  and never overwrites a different live run. `--json` on both. New codes E722
  (the parcel does not verify) and E723 (a different live run is in the way).
- **`cig bench --save` and `--against`** (#179, step 2). `--save NAME` keeps a
  run as the baseline `.cig-bench/baselines/NAME.json` (every sample, the
  binary's sha256, the machine's conditions). `--against WHAT` measures a
  saved baseline, a release version, a git ref or a binary against this
  checkout, **interleaved** (A and B take their samples in turn, the order
  alternating by pair, so a drift cancels) and judges each case with a
  Mann-Whitney U test: `faster` or `SLOWER` only when p < 0.01 and the median
  moved by more than 2%, with the p-value, the rank-biserial effect and the
  change. A release is fetched and its sha256 checked before anything runs; a
  git ref is built in a temporary worktree through the manifest's
  `[bench].build`; a baseline whose binary is gone is compared with its saved
  samples and reported as not interleaved. The manifest gains `format = 1`
  (any other format is refused, and baselines carry it too) and
  `[bench].build`, `[bench].binary` and `[bench].watch`. A plain run now
  replaces a command named like the product with the running cig (or
  `[bench].binary`), as the A/B sides do. See `docs/BENCH.md`.
- **`cig bench --watch`** (#179, step 3) reruns the cases when a file in
  `[bench].watch` changes, running `[bench].build` first (a failed build keeps
  the last numbers), cheapest case first, a case's own `watch` globs narrowing
  what reruns it. A live table on a terminal; one line per case per build
  without one (or with `--plain`); one JSON object per line with `--json`.
  Keys `q`, `r` and space are read only when stdin is a terminal.
- **The box's watch (cig-script#106, step 3).** `box: { watch: true }` reports what a
  boxed hop opens for writing, connects to, sends to and runs, as it happens: one
  JSON line each, appended to the hop's event log (`$CIG_EVENTS` in the hop's
  environment) and given back as `r.events`. `watch: "reads"` adds every file it
  opens. A seccomp user-notification filter in the hop answers only the calls
  worth seeing; a supervisor thread in cig reads them and lets them go, since
  the watch is for seeing and the mounts and namespaces are the boundary.
  Where the kernel has no user notification the same calls are traced with
  ptrace, slower, with a note (`E779`); a watch that cannot be had either way
  refuses the hop. io_uring, already refused in a contained hop, now leaves an
  event and a note (`E776`). Tests: `the_watch_reports_open_connect_exec`,
  `the_watch_falls_back_to_ptrace`, `a_hop_cannot_use_io_uring`.
- **Windows state-directory DACL** (#105, K2): the state directory (tin, runs,
  keys) gets a protected DACL naming only the current user and SYSTEM, set
  when it is made (`windows-sys` with `Win32_Security_Authorization`); `cig
  doctor` checks it and prints the `icacls` line that fixes it. cig's own
  process also gets a DACL that denies another process of the same user
  `PROCESS_VM_READ`/`VM_WRITE`/`VM_OPERATION`/`CREATE_THREAD`/`DUP_HANDLE`.
  Tests run on the Windows runners. On macOS an unboxed hop has no Seatbelt
  profile yet; what that leaves open, and that the kernel-level protections are
  Linux's, is stated in SECURITY.md and docs/BURN.md.
- **A command waits a bounded time for a rekey.** A command that needs the key
  while `cig tin rekey` holds the tin now waits at most `rekey_wait` seconds
  (default 30; 0 = do not wait) and then stops with `E720` saying a rekey is
  running, instead of waiting without end.
- **`cig tin vault install|uninstall|gc|update`** (#105, V3). `install` makes
  the `_cigtin` account, the private store, the daemon in
  `/usr/local/bin`, a systemd service (Linux) or launchd job (macOS), and a
  sudo rule that lets the installing user run `cig-vault gc` for their own
  uid as `_cigtin` with a password (never setuid, never NOPASSWD); every step
  runs through sudo and `--dry-run` prints them. `uninstall` removes the
  service and the rule and leaves the store's objects; `--purge --yes`
  removes the store and the account. `gc` sends the objects the runs name
  and prints what the vault would collect; `--apply` removes it, `--now`
  ignores the seven-day grace; an empty live set is refused. `update` swaps
  the daemon and restarts it. Windows says it has no transport yet.
- The vault's code is `E724` (E722 and E723 are the parcel's).
- **`seal_key = passphrase`** (#105): the tin's key derived from a passphrase
  with Argon2id, stored nowhere, for a machine with no keyring. The
  parameters, salt and a check value are recorded in `seal.kdf` (keys folder,
  copied beside the tin) so a wrong passphrase is refused by name and a
  rewritten cheaper record is refused. The passphrase comes from the
  terminal or `--seal-key-fd N`, never from the environment or argv.
- **The vault** (#105, L7): new crate `crates/cig-vault`, the `cig-vault`
  helper that runs as its own account (`_cigtin`). It keeps the tin's objects
  (plain, chunk, recipe, sealed) under the tin's own ids, one tree per user by
  the kernel's peer credentials, takes them as open file descriptors it
  hashes itself, and has no delete: `store`, `fetch`, `verify`, `has`, `list`
  and a `gc` that only reports; removing is `cig-vault gc --apply` as its
  account. cig hands every committed object to it when the account exists
  (`vault = auto|on|off`, `vault_socket`), falls back to the tin when it does
  not answer (`E724`, listed in `tin/vault-pending` and handed over the next
  time it answers), and fetches a missing or changed tin object back from it
  at restore. `tests/attack/` is a test target; `the_vault_has_no_delete` and
  `a_stopped_vault_falls_back_and_catches_up` run in the VM.
- **A faster tree-walker, first two steps (#146).**
  - **The static Linux build uses mimalloc.** musl's own allocator made every
    script that allocates 2 to 5 times slower than the same code on glibc
    (an allocating loop made 10,305 `mmap` calls; it now makes 11), so
    `x86_64`, `aarch64` and `armv7` musl builds link mimalloc as the global
    allocator. Every other target keeps the system allocator. The release
    job needs `musl-tools` for the C part. `tests/mmap_gate.rs` counts the
    memory-mapping calls of a steady-state script and fails past 48, or if
    four times the work adds more than 8.
  - **Names are resolved when the script is checked.** `cig check` records,
    for each use of a name, how many scopes up it is and which slot, and
    scopes keep their names in an array in declaration order: a read is a
    position, not a search. A name the checker cannot be sure of (one a
    function body read before its scope declared the same name, anything in
    an `unburn { }`, anything while a pass is recording) is looked up by name
    as before; a tree that was never checked is too. Behavior is unchanged:
    outputs, error codes, messages, positions, backtraces, the step count and
    the journal are the same, and a debug build checks every resolved read
    against the lookup by name. `tests/walker.rs` holds the error corpus
    from before the change.
  - **Scopes come from a pool.** A scope that ends hands its slot array,
    with its name buffers, to the next call, block or loop turn, so a call
    and a loop turn make 3 allocations instead of 9.
- **`cig explain --layers FILE:LINE:COL`** (cigar-script#13) hands the place to
  the `cigar` on PATH with the same `--json`, `--plain` and colour choices and
  gives back its exit code; with no cigar installed it is E800, naming
  `ciginstaller install stick cigar`. `cig explain <code>` is unchanged.
- **Big files are chunked and restored on every core, and a hop can use change
  notifications** (#148). A file of 16 MiB or more is cut into chunks on all cores
  at once (each 8 MiB stretch from its own start, joined where the chunk
  boundaries meet) and hashed in parallel; the chunks, the recipe and every hash
  are exactly the serial path's. A restore of a big recipe checks each chunk and
  writes it at its own offset with `pwrite` on up to eight threads, and asks the
  kernel to start the writeback at once: a 256 MB restore went from 261 ms to
  85 ms (best of 5, warm cache). New setting `hop_watch` (off by default): a
  process that runs several hops keeps an inotify (Linux), FSEvents (macOS) or
  `ReadDirectoryChangesW` (Windows) watch on the pack, and a hop over a tree the
  watch saw nothing touch skips the scan before it, the scan after it and, with
  `hop_statcache` on, the per-file `stat`; any overflow or doubt falls back to
  the walk. A hop no longer walks its pack a second time just to count what each
  `touches` glob matches, and a stat-cache hit is no longer looked up twice in
  the tin; a hop whose every file was a cache hit leaves the index alone (no
  rewrite, no `fsync`). A write through a writable `mmap` raises no
  notification, which is why `hop_watch` is opt-in.

- **License: FSL-1.1-ALv2.** The code moves from Apache-2.0 to
  the Functional Source License 1.1 with an Apache-2.0 future license: free to
  use, study, change and share, not to sell or to offer in a competing
  product or service, and each version becomes Apache-2.0 two years after it
  is made available. Every release through v1.20.0 stays Apache-2.0 and can't be taken back; the last Apache-2.0
  commit is the tag `apache-2.0-last`, and [LICENSING.md](LICENSING.md) holds
  the table. `LICENSE` is the publisher's text, `LICENSES/FSL-1.1-ALv2.txt`
  carries it beside the others, and `NOTICE`, `REUSE.toml`, the Cargo
  `license` fields, every SPDX header, the README and the trademark policy
  say the same. Documentation stays CC BY 4.0. Programs built with CigCompile embed cig, so from the first FSL release the runtime they carry is FSL-1.1-ALv2 code. Contributions now come in
  under the contributor agreement (`.github/CLA`, signed by a comment and
  recorded by the `cla` workflow) instead of the DCO. Decision record:
  `docs/decisions/0001-licence.md` (cig-installer#27).

- **A run no longer reads the whole history to start** (#184). The ledger's
  append refuses a last line no key verifies (`E764`; `E760` is the journal's
  chain) and leaves the ledger as it was; `cig runs --verify` and `--deep`
  report the ledger's own chain, name the line and exit non-zero. `last_good`
  comes off the run index and reads one `run.json` to confirm it; the sweep of
  dead box layers visits only runs the index flags (written before a run's
  layers are made). An index that no longer fits the runs folder (a record an
  older cig added) sends both through the folder, as before, and brings the
  index level. `run.json` is parsed once.
- **`cig runs`** prints the newest 50 runs through one buffered write; `--all`
  lists every run (`--json` always does). **`cig runs pin <id>`** and
  **`cig runs unpin <id>`** are the short ways of `--pin` and `--unpin`, and
  **`cig run --pin`** pins the run it makes.

- **The family's new error ranges are reserved in the registry**, so nothing
  else takes them: `E530`-`E549` `cig net`, `E570`-`E579` CIG.OS, `E589`-`E599`
  cigo's offsite backup (the blacklist family is now `E580`-`E588`; `E589` was
  never used), `E1800`-`E1899` and `E1900`-`E1999` ciginstaller, `E2000`-`E2099`
  cigo's agent family, `E2100`-`E2199` the guard's level 5, spyware and
  anti-forensics checks, `E2200`-`E2299` firmware. `cig explain` lists a
  range's codes by number, not by text.
- **`cig unburn --force` on a run left `unburn_failed` retries only the entries
  that failed** (#132), with the changed-since checks overridden. It no longer
  restores again what an earlier pass put back, which an older run's own
  unburn may have rewound since. `--force` on a run rolled back cleanly still
  redoes everything.
- **Reports run through `ciginstaller`.** `cig crash list|show|send|delete`
  are stubs for `ciginstaller crash ...` with the same arguments; `cig crash
  flush`, `submit` and `announce-fixed` stay, because capture and the local
  queue work without the installer. `cig report` is the short way into
  `ciginstaller bug`: `cig report` is `bug cig`, `cig report <run> [--send]`
  is `bug --run <run> --part cig [--send]`, `cig report <run> --out FILE` is
  `ciginstaller report <run> --cig --out FILE`. `cig report <run>` no longer
  writes `~/.cigscript/reports/<id>.json` by itself. `cig --json report <run>`
  and `--out -` still print the bundle. A stub with no installer says so in two
  lines and exits 127.
- **`cig report-bundle <run> --json`** (hidden) prints a run's bundle on stdout
  for the installer, writing and sending nothing (exit 3 for an unknown run).
  The bundle gains a top-level `repro`: the script, and `verified: true` only
  when it reproduced in a sandbox on this machine as the bundle was made,
  otherwise `false` with `why`. `cig __crash` (hidden) is the ashtray's own
  list, show, send and delete.
- **"Please report it" names `ciginstaller bug cig`** (E900, E901, the crash
  notice) with the issues page as the fallback; the cheat issue template asks
  for `ciginstaller status` and the `ciginstaller bug cig` output.

cig is installed, updated, removed and checked by `ciginstaller`; cig keeps
only what it alone can know.

- **`install.sh` and `install.ps1` redirect.** Each says `cig is installed
  by ciginstaller now: ciginstaller install stick cig`, prints how to get
  the installer, installs nothing and exits 1. They go in a later release.
  Release assets, names and checksums are unchanged: the installer reads them.
- **`cig update`, `cig uninstall` and `cig doctor` are stubs.** They run
  `ciginstaller update [--check]`, `ciginstaller uninstall cig` and
  `ciginstaller doctor --tools`, with its exit code; with no installer found
  (on `PATH`, `$CIGSCRIPT_HOME/bin`, `~/.cigscript/bin`) they say so and exit
  127. `--to` and `--allow-downgrade` are explained: updates come by carton.
  `cig doctor <run>` is unchanged.
- **Hidden entries for the installer.** `cig __doctor [--json] [--fix]` is
  the product half of the doctor (run records, interrupted runs, the ledger,
  the ashtray, the tin and its key, the guard, the box, the history budget)
  in the installer doctor's finding shape; `cig crash announce-fixed` says
  which reports you filed were fixed.
- **Removed:** self-replace and the PATH and package-manager fixes. `E805`
  and `E806` are retired (kept, never emitted); next-step text names
  `ciginstaller update`.

## 1.20.0 — 2026-11-09

Passes: one primitive for every "already checked" in the family, and the
first things that use it: a trial that remembers, parcels that say who
made them, a doctor that asks the kernel once; and a ledger whose appends
take turns (#186).

- **`pass`: checked once, trusted exactly as long as it is true** (#186). A
  pass is a small authenticated record of what was checked, every input
  the check depended on (recorded while it ran, never declared by hand),
  the result, and the caveats under which it holds. Checking it again is a
  MAC or a signature and a look at each input, whatever the work it stands
  for.
  - `pass.issue`, `find`, `memo`, `check`, `narrow`, `spend`, `show` and
    `recording` in scripts; `cig pass list`, `show`, `verify`, `narrow`,
    `revoke`, `export`, `import`, `log`, `stats`, `key` and `gc`.
  - The recorder sees every read the work makes: files (from the same read
    the work gets), folders, absences, variables, the program a name
    resolves to, and a digest of each global the work reads. A hop says
    what it reads with `reads: [paths]` (a folder covers everything under
    it) and runs with a small recorded environment (`env_reads: [names]`
    adds to it). Anything a recording cannot see into makes the work
    open-world (E731); a variable from the function around the work is
    refused (E732), as is a change to the world inside it (E733).
  - Anyone holding a pass can narrow it (`within`, `until`, `for`,
    `boxed`, `network`, `args`, `cig >=`, `build`, `agent`, `once`, `max`,
    `needs`), and nobody can widen it. A narrowing keeps its spends.
  - Local passes are HMAC-chained under subkeys of the tin's key, their
    content digests keyed; shareable passes (`cig pass export`, sealed and
    expiring by default) carry Ed25519 signatures another machine checks
    against allowed signers scoped per kind. Approvals, verdicts and rules
    never come from another machine; a `human-yes` comes only from a human
    authority whose key root installs, and none exists by default.
  - Revocation by id (and everything narrowed from it), by kind (an epoch),
    and by `cig tin rekey`; spends, revocations and epochs are ledger lines,
    and the state folded from them refuses a ledger cut, swapped or
    deleted under it (E739). A dry run vouches for nothing.
  - The verifier lives in its own crate, `crates/cig-pass`, beside a
    threat model, with property tests and fuzz targets (run in CI).
  - Docs: `docs/PASS.md`. Errors: E730 to E739, E809.
- **The trial remembers** (#186). A trial's verdict is kept as a `trial`
  pass over what this cig's dry run read, the script and the proved
  cig's binary; the same script, arguments and versions with none of
  that changed is a lookup, with no dry run on either version.
- **Parcels carry a pass** (#186). `cig parcel` writes `<parcel>.pass`
  beside it, a sealed shareable pass over the run and the manifest's
  digest; `cig unparcel` says who made the parcel, and `--require-pass`
  refuses one without a pass that holds here. New config keys:
  `pass_allowed_signers`, `pass_budget`.
- **Doctor asks the kernel once a day** (#186). The box check makes
  namespaces to see what the kernel allows; its answer is now a `doctor`
  pass over the kernel's release, the boot, its namespace settings, its
  file systems and mounts, the variables the check reads and who runs it
  under what confinement (uid, seccomp, no_new_privs, AppArmor), held for
  a day at most. Doctor remembers only on a machine that already has a key:
  looking never makes one.
- **CI carries passes between jobs** (#186): one job checks the examples
  under passes and exports them, the next verifies them against its key.
- **The ledger takes a lock for every append.** Two runs appending at once
  could chain onto the same head and fork it, after which `cig runs
  --verify` called the ledger broken. Appends now take turns.

## 1.19.0 — 2026-11-09

The tin kept further from what it protects: hidden from boxed hops, a key
that rotates and wipes itself, parcels that can carry it, and a keys
folder that is private and checked; hops that read only what changed; a
history that stays quick as it grows, with a whole-history verify that
reads every journal; `cig bench`, one benchmark tool for the family;
installers that tell a missing file from a failed download.

- **The installers tell a missing file from a failed download.**
  `install.sh` and `install.ps1` called a release asset missing whenever
  its download failed. A 404 is now "missing"; any other failure names
  the HTTP code and says to try again, and `install.ps1` tries each
  download three times before it gives up.
- **The keys folder is private, and checked** (#176). With `CIGSCRIPT_HOME`
  under a shared parent (`/tmp`, `/var/tmp`, `/dev/shm`), the keys folder
  landed at `<parent>/.cigscript-keys`, one folder for every user on the
  machine. Another user who made it first could plant a `seal.key` the
  victim's runs then sealed and signed with, delete the ledger, or refuse
  every other user's run with `E802` on `rekey.lock`.
  - Under a world-writable or sticky parent the folder now has a per-user
    name, `.cigscript-keys-<uid>`. A private parent keeps
    `.cigscript-keys`, and a folder of yours under the old shared name
    that is still private stays in use, so nothing on an existing install
    moves or is left behind.
  - The folder is made 0700 from the start, through one helper every path
    uses (the key reader, the ledger, the rekey lock), and a folder that
    appeared while it was being made is checked like any other.
  - OpenSSH-style checks: the folder must be ours and not writable by
    others; the ledger and the lock ours and regular files (a symlink is
    refused) before a run. The seal key is checked where it is read, on
    the file actually opened (no link followed, no gap between the look
    and the read): ours, one name (a hard link is refused), closed to
    others. A key others could read is refused with advice that keeps it
    (`chmod 600`, then `cig tin rekey` if anyone could have read it), and
    a leftover key file does not stop a run whose key is in the keyring.
    The ledger and the lock hold no secret, so one of ours that is only
    too open is made 0600 and used.
  - Each refusal is the new `E721`, naming the path, the owner (by uid)
    and the mode, and saying what to do when the owner is you under sudo.
    `CIG_KEYS_DIR` and `CIG_SEAL_KEY_FILE` get the same checks; a missing
    `CIG_SEAL_KEY_FILE` parent is made 0700, and one that is there is left
    as it is (it used to be chmod-ed). A key import writes without
    following a link.
  - `cig doctor` says where the folder is, who owns it and its mode, and
    names what a run would refuse; it never makes the folder. Windows is
    unchanged (`%TEMP%` is per-user).
- **`cig runs --verify` catches a cut journal, a missing ledger and a
  run the ledger never saw** (#177). The whole-history check from #149
  (`cig runs --verify` with no id) now reads each journal's last line
  on the fast path and compares its computed chain head with both the
  record's saved head and the ledger's head for that run, so a journal
  cut short, an older journal swapped back in or a stale cached record
  no longer passes as `ok`. A missing, empty or unreadable ledger,
  with sealed runs on disk, is a problem (not a silent `ok`): the
  fast path falls back to a deep walk so the chains are still checked,
  and the exit is non-zero. A run with a chain head and no ledger line
  is a problem (`the ledger has no record of this run`), except for
  runs recorded by cig 1.16 and earlier, when the ledger did not exist
  yet. `cig doctor` names a missing or empty ledger too, so the state
  of the ledger shows beside everything else it checks. The summary
  line says what was actually checked (`heads checked against the
  ledger and each journal's last line`). New tests:
  `verify_all_catches_a_cut_journal`,
  `verify_all_catches_a_replaced_journal`,
  `verify_all_with_no_ledger_is_not_ok`,
  `verify_all_with_an_empty_ledger_is_not_ok`,
  `doctor_says_the_ledger_is_gone`.
- **The history stays quick as it grows** (#178). `cig run` and `cig
  runs` slowed with every run ever made, not with the runs kept: the run
  index only grew, every ledger append re-verified the whole ledger, and
  the listing's missing-runs note compared the ledger with itself.
  - After each append the index compares its size with its size at the
    last fresh write (one `stat`; the size is kept in
    `runs-index.fresh`), and past twice that plus 64 KiB rewrites itself
    as one line per live run, under the same lock.
  - A prune (`--prune`, `keep_runs`, `keep_days`, `history_budget`) ends
    with one rewrite instead of a line per run, and `keep_runs` reads the
    live count from the index before it lists anything.
  - A ledger append reads only the ledger's last two lines: the head it
    chains on, and the subkey the last line verifies under. The whole
    chain is still verified wherever a verdict is read (`cig runs
    --verify`, `cig tin verify`, a rekey).
  - The missing-runs note and the whole-history verify read each run's
    ledger record from one pass, where they scanned the ledger once per
    run.
  - `cig runs --reindex` rebuilds the index from the run folders by
    hand, and `cig doctor` reports an index more than 4× its live size.
  - Measured here with `keep_runs 100` and runs interleaved (the CPU on
    a power-saving governor): after 3,000 runs a `cig run` takes what it
    takes after 105 (37 ms against 38), and the index holds 100 lines.
    `cig runs` takes 10 ms against 2.7: it still reads the ledger once,
    about 1.2 ms per thousand lines here, where #178 measured 639 ms at
    9,000 runs.
- **`cig bench`** (#179, step 1). One benchmark tool for the whole
  family: each repository describes its cases in `bench/bench.toml`, and
  `cig bench` reads that manifest, checks each case's output first (a
  wrong answer is `WRONG` and gets no time), samples the right ones in
  batches, and reports median, p10, p90, CV and peak resident set with
  the machine's conditions beside them. Output in a plain table, in
  Markdown (`--markdown`) or in JSON (`--json`). Exit 0 when every case
  was timed, 1 when any was WRONG or failed to run, 3 when the manifest
  or usage is wrong. Isolated by default: each sample gets a fresh
  `HOME`, `CIGSCRIPT_HOME` and `CIGO_HOME`, removed after the sample,
  so a case cannot touch the developer's real state while it is
  measured. Unknown keys in the manifest are refused with their line
  number. Fields reserved for later steps (`[bench].build`, `watch`;
  per-case `config`, `gate`, `score`) are accepted and ignored for
  now, so a manifest written for the whole feature still parses. The
  upcoming steps carry `--save` / `--against` with interleaved A/B,
  `--watch`, `--timings` / `--stats` / `--syscalls`, the family runner
  and a reusable CI workflow. Docs: `docs/BENCH.md`.
- **`tin/` and `runs/` hidden from a boxed hop** (#105). The guard no
  longer leaves the tin visible to a hop and read-only, it hides it: in
  the hop's mount namespace an empty tmpfs goes over `~/.cigscript/tin`
  and another over `~/.cigscript/runs`, and the one file under them the
  hop legitimately writes to (its burn-protocol journal, the file
  `CIG_JOURNAL` names) is bound back through the fresh `runs/` tmpfs so
  the protocol keeps working. A hop that lists either folder sees
  nothing; other runs' records and the tin's objects are out of its
  sight. When `network: registry` is on, the run's proxy socket folder
  under `runs/` is bound back the same way, so the forwarder stays
  reachable. The inbox (`inbox/<run>/`) sits outside `runs/` and is
  untouched, so a cig started inside the hop keeps the inbox as its own
  state root and its run comes in as a child unchanged. A guarded
  unboxed hop under `tin_guard = on` gets the same hiding. Where the
  tmpfs mounts refuse (an unusual kernel), the fallback is the tin
  read-only (as 1.10.0 onwards), and `tin_guard = on` refuses with
  `E712` as before. No new setting: the hide is what `tin_guard`
  already asks for.
- **Quick at ten thousand runs** (#149). `cig runs` reads a compact
  **run index** (one JSONL file under the cig home, kept in step as
  runs start, finish, are pruned, forgotten or unburned) instead of
  opening every run folder. At ten thousand runs the listing lands in
  about 80 ms, under the 200 ms target, measured. Writers hold an
  advisory lock on `runs-index.lock`, so two concurrent runs never
  interleave; a hand-edited or hand-deleted `run.json` is caught on a
  cheap stat (same (mtime, size) as the index wrote, or the record is
  re-read); a torn tail from a crashed append is a cache miss, so the
  next listing rebuilds the view from the folders and says so once.
  `cig runs --verify` with no id now checks every run's chain head
  against the ledger (no journal opened); `--deep` walks each journal's
  full chain as `cig runs <id> --verify` does, and is opt-in because it
  is slower. E704 attribution keeps the one-pass-per-path, first-twenty-
  named behaviour from #128. New tests: `runs_index_survives_a_crash`,
  `runs_list_equals_a_folder_scan_for_a_mixed_history`, and
  `runs_index_is_consistent_under_two_concurrent_runs`.

- **A key type that wipes itself** (#105). The 32-byte master key (and the
  HKDF subkeys derived from it) live in a type that is not `Copy`, so a
  move leaves no stack copy behind, and whose `Drop` zeros the bytes
  through a volatile store, so the allocator cannot hand them out again.
  A compile-time assertion refuses a `Copy` impl on it, so a later change
  that would quietly undo the protection stops the build instead. The
  wipe function is also used on the hex-text buffers the key readers
  (file, keyring, descriptor, Argon2 output on export/import) hold for a
  moment, so those too never sit cold in freed memory. Key equality is
  constant-time: the rekey's keeper read-back compares the fresh read
  with the value just written without leaking a mismatch position.
- **`cig tin rekey`** (#105). Makes a fresh master key and re-seals every
  sealed object the tin holds and every sealed snapshot each run keeps;
  the keeper (keyring or key file) then carries the new key. A rekey
  waits for no one and refuses while a run is in progress: every cig
  process that will seal or sign takes `rekey.lock`'s shared lock at
  its first key read and holds it for life, and `cig tin rekey` tries
  the exclusive lock non-blocking and refuses with `E720` — "a run is
  in progress" when the shared lock is held, "another rekey" when the
  rekey marker is on disk. A run started while a rekey holds the
  exclusive lock blocks on the same key read (with one note on
  stderr) until the rekey finishes, then uses the new key. Each
  object's plaintext stays in memory the whole time (no
  `.reseal-plain` beside it); the new sealed copy is written to a
  `.rekey` temp, decrypted with the new key to verify, then renamed
  onto the original. Before any re-signing, every format-3 journal
  and the ledger must verify under the current key — a chain that
  does not fit, a journal signed by another key, or one that cannot
  be verified under any key this tin has refuses the rekey with
  `E720` naming the run, and nothing on disk is changed, so no
  untrusted chain is laundered into a new signature. Unsigned
  (format-2) journals are left as they were, never quietly upgraded
  to signed. The signed journals and the ledger are re-signed under
  the new master's subkeys in the same pass, the ledger rewriting
  `head` only on the last record for each run (an older ledger line
  keeps its historical head). Note: a ledger `head` kept somewhere
  else stops matching after a rekey; take the value from
  `cig tin head` again, then `cig tin verify --head` keeps its
  check. The keeper swap goes last and is read back and compared in
  constant time; only then are both stashes wiped (bytes zeroed
  before unlink) and removed, every fsync along the way is checked
  (nothing swallowed), and the `rekey.in-progress` marker deleted. A
  failed keeper swap leaves both stashes behind with a clear error;
  every sealed object is still readable, and a later
  `cig tin rekey` finishes the job. On resume (a crashed earlier
  rekey) the keeper's current key must equal one of the stash keys
  by a constant-time compare: a planted `seal.key.old` /
  `seal.key.new` pair from someone who does not know the primary key
  cannot satisfy it, and the rekey refuses. The same constant-time
  check protects the fallback keys: `secondary_keys` returns the
  stashes only when the marker is on disk AND each stash is mode
  0600 owned by the current user AND the primary equals one of the
  stashes, so a planted marker + stash cannot make a journal, ledger
  line or sealed object signed under an attacker's key verify or
  open. During the mid-transition window between the walk and the
  keeper swap, `Journal::load` and `ledger::load` try each candidate
  subkey (current and stash-derived) and keep the one whose chain
  verifies; `ledger::append` signs the next line under the subkey
  that verified, not an independently-derived one, so a mid-rotation
  append never breaks the chain. Refuses with `E720` when the
  current key is not available, when the key came in on
  `--seal-key-fd`, or when a journal does not verify.
- **`cig parcel --with-key` / `cig unparcel --accept-key`** (#105).
  `cig parcel --with-key` embeds the 32-byte master key in the parcel's
  manifest. The parcel file lands at mode 0600 — a `--with-key` parcel
  is a secret, and the on-disk permissions say so, with the `.tmp` the
  parcel writes through opened `create_new` on 0600 so a leftover from
  an earlier crash never leaks its mode. If the key cannot be read
  when `--with-key` is asked, the parcel is not written and the
  command errors — never a quiet parcel that could not have been
  opened. `cig unparcel` refuses a `--with-key` parcel unless
  `--accept-key` is passed, naming the fingerprint computed from the
  CARRIED key bytes (not the manifest's own claim, so a tampered
  manifest cannot lie about its fingerprint); the same fingerprint is
  printed when the key is accepted. The raw key never leaves this
  process: `--json` output of `cig parcel` and `cig unparcel --show`
  strips `sealing_key` from the embedded manifest and carries a
  `sealing_key_fingerprint` field in its place, and the in-memory hex
  strings, `hex::decode` scratch Vec and the scratch
  `manifest.json` are wiped before they are let go. When accepted,
  every sealed object and snapshot in the archive is validated
  against the carried key before anything is written (one that does
  not open under it refuses the whole parcel), and the sealed
  snapshots the run keeps are re-sealed under the local key in the
  staged directory BEFORE the run is renamed into place — a failed
  import leaves no half-converted run behind.
- **New error code.** `E720` (burn, kernel): a rekey cannot be done.
  Covers "the current key is not available", "the keeper is a
  descriptor for this run only", "another rekey holds the lock", "a
  journal or the ledger does not verify under the current key" and
  "the keeper would not carry the new key", with the fix as one
  command.
- **The stat cache** (#148, opt-in). `cig config hop_statcache on` tells the
  tin to keep a per-pack index at `~/.cigscript/tin/statcache/<pack hash>`
  of each touched file's `(dev, inode, size, mtime_ns, ctime_ns, mode)`
  next to the sha256 the tin kept it under, so a later hop whose files
  match the index reads none of them. A file edited within the filesystem's
  timestamp granularity of the index's own save is re-hashed anyway
  (the racy-git rule), and a size-preserving edit with a restored mtime is
  caught by `ctime`. A restore is never trusted to the index: `E704`
  checks before-bytes and after-bytes as before, so a corrupt or stale
  index can only lose the optimisation. `cig tin verify --statcache`
  re-hashes everything the index remembers and drops a lying entry as a
  tripwire. Default stays off until the `racy_edit_fuzz` test has run a
  history on each platform (Unix only this release). Measured on this
  machine, 10,000 files of 10 KiB each: second hop drops from ~540 ms to
  ~200 ms; the index file is 1.09 MiB.


## 1.18.0 — 2026-11-08

What a box was asked for and is made of, the runs that went and a
budget for the rest, a program's own stretch, hops that skip their
caches, and the burn tests for compiled programs.

- **A boxed hop says its box** (#106). The plan and `cig runs <id>` said
  `(boxed)`; they now say what the box was asked for,
  `(boxed: network registry, allow registry.npmjs.org, contain)`: the
  network always, the rest where it is not the default. The terms are
  recorded with the hop and left out when empty, so older cigs read the
  journal as before; a bug report still says only `(boxed)`.
- **`cig doctor` says what the box is made of** (#106). A `box` block
  lists the user, mount, network and PID namespaces and overlayfs, each
  tried on its own, so a box that cannot be made says which part is
  missing; a refused user namespace names the likely cause (AppArmor's
  `kernel.apparmor_restrict_unprivileged_userns` on Ubuntu, or a
  container's seccomp). Off Linux it says the box is Linux's.
- **A hop skips what it rebuilds anyway** (#148). `skip: ["build/**",
  ".cache/"]` on a hop leaves those paths out of the tin, the way a
  `.cigignore` line does: what the hop changes there is neither kept nor
  journaled, so it cannot be undone, and the hop does not pay to keep a
  cache. `cig check` says so on the hop's line (`E310`), or that `skip` does
  nothing in the box, whose layer keeps every change. The `hop_skip`
  setting (`cig config hop_skip "**/.cache/**, *.log"`) adds globs every
  hop leaves out. The plan shows `(skip …)`.
- **`cig runs --pruned`** (#149) lists the runs that went on purpose, from
  the ledger, newest first: when, how (`pruned`, `forgotten` by
  `--forget`, or `budget`), and the status each last had, so a missing run
  is explained.
- **A disk budget for the history, off by default** (#149). `history_budget`
  (a size like `500MB` or `2GB`, base 1024; `off`, the default, so nothing
  is pruned on upgrade) caps the history as it grows: the run records and
  the tin. Past it, after a run and on `cig runs --prune`, the oldest runs
  go and the tin is collected; a tin object counts as freed only when the
  last run that refers to it goes, so no more is pruned than must be.
  Never pruned: a pinned run, a run with work left (running, interrupted,
  an unburn that failed), a run holding a box layer that waits for
  approval, a run younger than `history_keep` (30 days by default), and the
  newest run; the budget can be exceeded for them, and `cig doctor` says
  so. Each prune is listed by `cig runs --pruned` as `budget`. `cig doctor`
  shows the history's size and, with the budget off, suggests one (about
  5% of the free space, from 1 GB to 20 GB) without changing anything.
- **Programs put back a stretch of their own runs** (#149). A compiled
  program takes `--unburn-last N`, `--unburn-since AGE` and
  `--unburn-to <run>`, as `cig unburn` does for any run, and keeps to its
  own runs: another program's, and `cig run`'s, are left alone.
- **The burn tests run against another cig** (otmof-ops/cig-compile#6). The
  pack, hop, wall and CLI suites start cig through `CIG_TEST_BIN` when it
  is set: cig-compile runs them with a cig that builds each script and runs
  the program, so a compiled program's burns are held to the same tests.

## 1.17.0 — 2026-11-08

Stretches of history, a faster interpreter, and more of the tin's guard.

- **A stretch of history back in one command** (#149). `cig unburn --last N`
  puts back the newest N runs that changed something, `--since 2h` every
  run started in the last two hours (`90s`, `30m`, `3d`, `1w`), and
  `--to <id>` every run after that one, which stays; `--pack DIR` keeps to
  the runs that worked there. One plan first (the runs, the ops, the files,
  what is irreversible), a question at a terminal (`-y` skips it), and
  `--dry-run` stops at the plan. Then each run is put back as
  `cig unburn <id>` would, newest first. The first run refused stops the
  stretch, the runs after it undone and the ones before it untouched, and
  `cig unburn --continue` takes up the same stretch once that is resolved:
  no run is undone twice. A child run goes back through its parent, and a
  stretch will not start under a run that is still running.
- **Pins** (#149). `cig runs --pin <id>` keeps a run whatever `keep_runs`,
  `keep_days` and `cig runs --prune` say: the run before a migration or a
  release. `cig runs` marks it `(pinned)` and `--json` says
  `"pinned": true`; `--unpin` lets it go. The pin is a file in the run's
  folder, so the record keeps its format.
- **A faster interpreter** (#146, the first step). Scopes keep their names
  in a short list compared directly, and hash them with a fast hasher only
  past eight (the globals, the prelude), instead of SipHash on every read.
  `for i in a..b` counts instead of building the list of every number and
  copying it. On cig-compile's benchmark set this is 10% to 40% faster
  (`loop` 0.62×, `fib` 0.73×, `closures` 0.59×, `fannkuch` 0.65×, release
  builds on glibc), every output the same. `tests/steps.rs` holds the step
  budget line for line: four scripts, every `--max-steps` from 1 until they
  finish, 640 budgets, the same line and column as 1.16.1.
- **A range too wide is refused, never wrapped.** The width of `a..b` is
  computed without overflow, so `i64::MIN..i64::MAX` is E512 instead of
  wrapping (a release build) or a panic (a debug one).
- **A hop's files are staged on every core** (#148). Before a hop, every
  file it may change is copied into the tin and hashed; that now runs on up
  to eight threads, the results in the files' order, so the journal is as
  before. A hop over 3,020 files on tmpfs: 277 ms to 234 ms.
- **The tin's key on a descriptor** (#105). `cig --seal-key-fd N` reads
  the key (the 64 hex characters a key file holds) from open descriptor
  `N` at start-up, closes it, and holds it in memory only: in CI the key
  sits in no file and no environment variable, no key file is made, and
  nothing cig starts inherits the descriptor (`0` is read and then pointed
  at `/dev/null`). Programs take the same flag. `cig doctor` names the
  keeper and skips the backup reminder. Unix only; on Windows
  `CIG_SEAL_KEY_FILE` stays the headless way.
- **The ledger is a tripwire** (#105, L6). A journal the ledger catches cut
  short or swapped (E709) is also a tripwire report: under `reports`, with
  no path in it, and none from a dry run.
- **The key, wiped and kept out of swap** (#105, L5). The text a key was
  read from (a key file's hex, the keyring's answer) is zeroed before it is
  let go, and the page holding the cached key is `mlock`ed where the system
  allows it. A test reads every file cig writes, and everything it prints,
  for the key and finds none.
- **Spotlight leaves the state directory out** (#105, L2): on macOS it
  carries `.metadata_never_index`.

## 1.16.1 — 2026-11-07

A fix for the box's registry network.

- **A boxed hop that connects at once reaches the forwarder.** In the
  box's registry network the forwarder (a fresh process: a compiled
  program reads its own payload first) bound its port only once it had
  started, and the hop was started beside it, so a hop that connected at
  once could be refused (curl's exit 7). The box now makes the listener
  before the hop exists and hands it to the forwarder, so an early
  connection waits in its backlog. This, not the proxy's refusal order
  fixed in 1.16.0, is what made cig-orchestrator's agent box go on now and
  then in CI where it should have waited.

## 1.16.0 — 2026-11-07

Retention and a wider self-check for the tin, a fix for the box's network,
and a code cigcompile asked for.

- **A refused connection is always seen** (the box's registry network).
  The proxy answered a refused CONNECT first and recorded it after, on its
  own thread; a client that exits on its answer could end the hop before
  the record was written, so E771 was missing and a run that should have
  waited went on (cig-orchestrator's agent box, now and then in CI). Each
  refusal is recorded before it is answered.
- **E1009: a script whose name is not printable** (cigcompile). cig refuses
  to run a program whose record holds an invisible character (E1050, since
  1.15.1); cigcompile now has a code to refuse to make one.
- **`keep_runs` and `keep_days`** (#105): prune run records after every run,
  as `cig runs --prune` does, each in the ledger: the newest N kept, or the
  records older than N days dropped. 0, the default, keeps every run, and
  neither drops a run with work left (running, interrupted, or an unburn
  that failed).
- **SECURITY.md says what protects the tin** (#105): from the scripts cig
  runs, from another user, and from someone with a copy, with the honest
  limits. A test proves cig is not dumpable while it holds the key: a hop
  sees cig's `/proc` entries owned by root, and `CIG_ALLOW_DEBUG=1` opens
  it again.
- **`verify_sample`** (#105): after a run that burned, objects drawn at
  random from the whole tin are checked against their names, beside the
  run's own, so an object an earlier run left that has rotted since is a
  tripwire on the next burn. 3 by default; `0` checks nothing. A random
  bucket, then a random object in it: a big tin costs no more to sample.

## 1.15.1 — 2026-11-07

A fix release for compiled programs and the journal, from review of 1.15.0.
Programs refuse rather than run as `cig` when they are damaged, unreadable
or raised (E1050, E1055, E1054), a run that burns nothing never asks for
the seal key, and two hops over one file roll back.

- **A program never runs with raised rights** (#134). Installed setuid,
  setgid or with file capabilities, a program ran its caller's `PATH` and
  kept its runs and keys where its caller's `CIGSCRIPT_HOME` and `HOME` said,
  with the rights of the file's owner: a caller's own `date` ran as root. It
  now refuses (E1054) before it reads any of that; a sudo rule is the way to
  let others run one as its owner.
- **A damaged program is never `cig`** (#135). A program cut short, or with
  bytes written after its trailer, ran as a full `cig`. A program now knows
  it is one without its trailer (its payload starts where its runtime's
  image ends, read from its ELF, Mach-O, universal or PE headers), and such a
  program is E1050. Zero padding after the trailer is fine, and so is a PE
  certificate table: a Windows program signed after it was built still runs.
- **A program that cannot read itself refuses** (#136). Installed
  execute-only and run by someone else, it could not find its script and ran
  as `cig`, commands and all. It now refuses (E1055), unless it is named as
  cig is (`cig`, `cig-runtime`, a release asset).
- **What a program says about itself shows as it is** (#137). Its `file`,
  `compiler` and `cig` refuse Unicode's invisible characters as well as
  control characters: the format characters, the bidi controls among them
  (U+202E made `tidy\u{202e}gpj.cig` show as `tidygic.jpg`), and the line and
  paragraph separators. `program::printable` is the rule, for cigcompile too.
- **A run that burns nothing never asks for the seal key** (#129). The
  journal writes its first line, and asks for the key, with its first entry,
  not when it is made: `cig run` of a script that burns nothing went from
  12 ms to 4 ms with the keyring (the ask was most of it). Such a run's
  record keeps no head and the ledger no line; a journal under a finished,
  headless record that holds lines after all is E760, and `cig runs <id>
  --verify` fails a journal it cannot read instead of passing it silently.
- **Two hops that change one file roll back to the start** (#125). The older
  hop's entry was checked against what the newer hop left, so `cig unburn`
  put the newer one back and then refused the older one ("changed after the
  hop ran"), and a retry was refused with E704 against the run's final
  state. An entry is now checked against what the newer entry's restore put
  there, in the same pass and on a retry.
- **Reports leave the machine over curl again** (#126). GitHub refuses an
  issue search without `is:issue` (422), so the curl route never filed
  anything; the search now says `is:issue`.
- **A sender that died no longer blocks every later send** (#127). The send
  lock records its holder's pid and start time, and a lock whose holder is
  gone is taken over, not waited on for ten minutes.
- **An E704 refusal on a long history takes as long as the unburn would**
  (#128). Naming the later run that changed each path read every later
  journal again for every path: 30-60 s over 300 runs. Each later journal is
  now read once, and the refusal names the first 20 paths and counts the
  rest (`--dry-run` lists them all).
- **E1008: a runtime that would tie programs to this machine's libc**
  (otmof-ops/cig-compile#27). cigcompile refuses to make a Linux program from
  a dynamically linked cig when it cannot use cig's static release instead;
  `cig explain E1008` says why and what to type next.
- **The repository is otmof-ops/cig-script**, named like the rest of the cig
  family (cig-orchestrator, cig-compile, cig-os). It was otmof-ops/CigScript;
  GitHub redirects the old name for the web, git, the API and release
  downloads, so an installed cig keeps updating. `cig update`, reports and
  the install scripts now name the new one.

## 1.15.0 — 2026-11-07

Compiled programs, the first stage of cigcompile (otmof-ops/cigcompile#2).
See [PROGRAMS.md](docs/PROGRAMS.md).

- **Compiled programs.** A script appended to the `cig` of the same version
  runs as one executable, through the same run as `cig run`: same kernel,
  journal, plan and rollback. It takes the run's flags before its own
  arguments (`--dry-run`, `--no-rollback`, `--max-steps`, `--light`,
  `--chains`, `--unburn`, `--explain`, `--cig-program`), `--` hands the rest
  to the script, and a mistyped flag is refused rather than passed on. It
  does not check itself at start, and it has no pin and no trial.
- **`cig runs` and `unburn` know them.** A program's run is listed by the
  program's name and shows its file, sha256, compiler and binary.
  `--unburn` puts back the program's own runs only (`E1053`).
- **The self-call marker.** `CIG_INTERNAL_SELF` marks cig's calls to itself.
  A program's binary answers only the ashtray's `crash flush --quiet` and
  the box forwarder's `internal-forward` as `cig`, never in a setuid
  process, and removes the marker from its environment. It never updates
  itself and never runs a repro.
- **Refusals.** A damaged program refuses to run (`E1050`) and so does one
  compiled for another cig (`E1051`). The sha256s are integrity, not
  authenticity: programs are unsigned until cigcompile#10.
- **`cigscript::cli::entry`.** The `cli` module is now in the library, and
  `src/main.rs` calls it. Nothing changes for `cig`.
- **Four-digit codes.** Codes compare as numbers, and `E1000` to `E1799`
  are the new families from cigcompile#11 (build, strength, types, layers,
  ownership, foreign, carton). `E1000` to `E1007` are cigcompile's and
  `E1050` to `E1053` are the programs'.
- **The runtime's version in its bytes.** Every cig carries
  `cig-runtime-version=<version>`, so cigcompile can tell which cig a binary
  is without running one built for another machine.
- **`no_rollback` in run records.** A run started with `--no-rollback`
  says so in its record.

## 1.14.0 — 2026-11-06

What cig-orchestrator needs to close the holes found testing it
(cig-orchestrator #80).

- **A contained hop's home writes, applied by name.** The home layer of a
  contained hop was never applied. `proc.apply_layer(layer, {home:
  ["~/.cache/**"]})` now also places the home writes the globs name (a
  tool's cache, its own config), so a guard can box an agent's command,
  keep its writes to startup files and the guard's own files from landing,
  and still let the rest through. They are checked against a digest of the
  home layer taken when it was judged (a home layer changed since applies
  nothing, `E782`), placed outside the pack as they are, and named in the
  result's `home`.
- **`cig tin keep` and `cig tin give`.** Another tool keeps a sealed copy
  of a file in the tin under its own label (the last list it verified, the
  entry it wrote in someone else's file) and reads it back. Each keep is a
  line in the ledger, so a copy deleted from the tin is missed (`give`
  exits 4 and says when it was kept), never taken for nothing kept (exit
  1); `cig tin gc` leaves kept copies alone.
- **A hop that only reads: `reads: true`.** Not journaled as a change, so
  a run of only such hops (a check, a lookup) prints no burn line; the pack
  is still watched around it, and anything it does change there is
  journaled as usual.
- **Codes for #80:** `E588` the blacklist file is gone; `E897` the agent
  went for the guard; `E898` a rehearsal that could not see. `E897` and
  `E898` were reserved for guard_scope's level 5 since 1.13.0 and never
  reported for it; level 5 takes codes of its own when it is built.

## 1.13.2 — 2026-11-06

- **Every run starts in milliseconds again, however long the history.**
  Before each run cig looks up the script's last good version, and that
  read every run's journal in full: on a machine with about a thousand
  runs, each start took two seconds (fifteen on a debug build). The lookup
  now reads each run's record alone, which holds everything it needs; a
  trivial run on that machine starts in 0.05 s.
- **No writes reported that the hop did not make.** A link inside the pack
  that leads outside it is watched for writes through it, shallowly. A
  link to the pack's own ancestors (a Wine prefix's `z:` leads to `/`) made
  cig watch the whole machine, and the system's own writes (`/var/log`,
  `/proc`) and the shallow walk's cap read as the hop's: hundreds of paths
  under `/etc` reported as `E752` for a hop that wrote nothing. Such a link
  is no longer watched, nor one into `/proc`, `/sys`, `/dev` or `/run`, and
  past the shallow walk's cap only what both walks saw is compared.

## 1.13.1 — 2026-11-06

- **A box with no pack is never a silent no-op.** In a script that
  declares no `pack { }`, a hop asked to run in the box ran on the real
  disk without a word, and one asked to be isolated (`box: {network:
  "off"}` or `"registry"`, `contain: true`) ran unprotected: no layer, no
  containment, no warning, against the box's own rule that an isolated hop
  is refused rather than run without it. An isolated hop with no pack is
  now refused before it runs (`E777`, naming the missing pack), and a plain
  `box: true` says it runs on the tin (`E763`), as it does where the kernel
  refuses the box. Scripts that declare a pack, cig-orchestrator among
  them, are unaffected.

## 1.13.0 — 2026-11-06

- **A hop's output, live: `stream: true`.** `proc.run` and `proc.shell`
  take `stream: true` to show the child's output as it arrives (its stdout
  on cig's stdout, its stderr on cig's stderr) while still capturing both
  whole, so a long install that runs through cig reads the way it does in a
  terminal instead of arriving all at once when it ends. What is shown is
  display only: the value, the exit-code contract, the timeout and every
  other rule in HOPS.md are the same as without it. cig-orchestrator's guard
  uses it for the package-manager commands it runs (cig-orchestrator #57).
- **`box: {quiet: true}`** for a script that judges a box's layer itself:
  it reads `layer`, `outside`, `refused` and `changed` and says what they
  mean in its own words, so cig's own lines about the layer (`E781`,
  `E780`, applied, dropped) are left out. A rehearsal that cig-orchestrator
  discarded right after no longer tells you to `cig box apply` it.
- **The guard_scope codes, `E892`–`E899`**, registered for
  cig-orchestrator's guard levels (cig-orchestrator #57) so `cig explain`
  and doctor know them: `E892` a piped download-and-execute cancelled,
  `E894` an agent's command waiting for a person, `E895` an agent that tried
  to approve itself, and `E896` the guard paused or off come from
  cig-orchestrator; the first run of a download, the system-wide gate's
  block, a suspicious launch chain and the boot-loop breaker (`E893`,
  `E897`–`E899`) are reserved for the parts not built yet.

## 1.12.3 — 2026-11-05

- **The blacklist family, `E580`–`E589`**, registered for cig-orchestrator's
  blacklist (cig-orchestrator #62), so `cig explain` and doctor know its
  codes: `E580` on the blacklist and `E587` a list that does not verify come
  from cig-orchestrator's guard; the rest (the two warnings, running
  anyway, a blacklisted server, an entry held for review, an old list) are
  reserved for the parts not built yet.

## 1.12.2 — 2026-11-05

- **A box whose setup is refused says why.** When the contained box could
  not be set up before the hop started (cig running as root, or no scratch
  folder outside your home and the pack, as with `HOME=/` in a service
  account or a container run as any user), the hop failed as `E551` "could
  not start `sh`: no such file or directory" and kept an empty layer
  (`E780`). It is now refused with the reason (`E777`, or `E712` under the
  guard); a plain `box: true` falls back to the tin with `E763`, as it does
  when the kernel refuses the box, and nothing is kept. `cig explain E777`
  names the cause.
- **`cig explain` says which codes come from cig-orchestrator.** The guard's
  findings (`E870`–`E889`) are registered here so explain and doctor know
  them, and every one was marked "planned: reserved for a feature that has
  not shipped yet", including the twelve cig-orchestrator has reported since
  1.3.0. The fourteen it reports through 1.6.0 now read "from
  cig-orchestrator: its guard reports it, cig itself never does" (`(cigo)` in
  the listings and in docs/ERRORS.md); the rest stay planned.
- **The release uploads the licence files once.** Every build job attached
  `LICENSE`, `NOTICE` and `THIRD-PARTY-NOTICES.md`, and two replacing the
  same file at once failed two jobs of the 1.12.1 release (its assets were
  all published and their checksums match). One job attaches them now.

## 1.12.1 — 2026-11-05

From a re-test of the tin's protections as an ordinary user (#112).

- **`cig runs <id> --verify` agrees with `cig unburn`.** It runs every check
  unburn runs before it touches anything, in the same order, and fails
  exactly when unburn would refuse, with the same code: the chain, the head
  the record saved, the ledger's line for the run (`E709`, which `--verify`
  did not consult), and the objects (`E703`). A `ledger` line joins
  `chain`, `head` and `objects`, and the refusal is printed with its code.
  A journal signed by another key no longer reads "intact" there (`E708`),
  and its head is not compared where unburn does not compare it.
- **`E760` names the signature on a signed journal.** In format 3 a line's
  link is a signature under the tin's key, so a broken one says "its
  signature does not match: this line was not signed by your key", and an
  intact chain is "each signed by your key"; format 2 keeps the hash wording.
  `cig explain E760` gains the format 3 cause.
- **A boxed hop with a network of its own sees cig's proxy alone.** The outer
  environment's proxy variables and their exceptions (`*_PROXY`,
  `npm_config_*proxy`, `GIT_PROXY_COMMAND`, `GLOBAL_AGENT_*`, `NO_PROXY`)
  lead nowhere from inside and are no longer passed on.

## 1.12.0 — 2026-11-05

The rehearsal box: a hop whose code you did not write runs so that
everything it writes is a layer cig reads afterwards, and nothing else on
the machine can be written (#106; for cig-orchestrator's rehearsal, its
#55 and #56). Linux.

- **`box: {contain: true}`.** The pack's roots layered with nothing passed
  through; a layer on your home itself, so `~/.bashrc` lands in it by any
  name; the box's own temp; then the whole tree read-only in one call and
  only the layers writable again. A `/dev` of its own (no input devices,
  cameras, sound or disks), its own IPC, host name, cgroup view and
  session, `no_new_privs`, and a syscall filter: no Unix socket, no new user
  namespace, no io_uring, ptrace, keyrings, BPF or mount calls, only this
  machine's architecture. Needs Linux 5.12, x86_64 or aarch64, a user that
  is not root, a network of its own and the PID namespace; refused (`E777`)
  where it cannot be had.
- **`box: {expect: [...]}`.** The hop's footprint as globs (`~/` for the
  home). What the layers hold outside it comes back as `r.outside` (with
  links into the home that it does not name, set-id files and unreadable
  folders reported whatever it says), with `r.changed` and `r.refused`, and one note
  (`E781`). Under `contain`, a hop off its footprint is held back.
- **Evidence.** A rehearsal or a contained hop that fails keeps its layer;
  the error's value carries it and the judgement.
- **`proc.apply_layer(layer)` and `proc.discard_layer(layer)`.** Apply a
  layer this run kept, journaled, only while it holds exactly what was
  judged (`E782`), or drop it.
- **A cig inside a contained hop** keeps a throwaway state; nothing of it is
  taken in.
- **`cig box discard`** now takes the layer's record and scratch folder with
  it; `cig runs --prune` and an unburn take a contained hop's scratch folder
  too.
- **A kept layer leaves no unreadable folder in the state directory.**
  overlayfs leaves its work folder at mode 0; a kept layer kept it, so a
  backup or anything else walking `~/.cigscript` was refused there. The work
  folders go when a layer is kept.
- **Fixed: a contained hop's network could not start when cig itself lived
  under /tmp.** The box's temp goes over /tmp, and the forwarder was started
  by its path after that, so a cig in a build tree or a tool folder under
  /tmp left the hop with no way out (npm then fell back to a stale cache
  after a minute of retries). The forwarder's program is held before any
  mount and started through that handle.
- **The proxy tries a registry's IPv4 addresses first**, five seconds an
  address: on a network that drops IPv6 (some VPNs do, against leaks) a v6
  address only times out.
- **Fixed: two senders could file reports at once.** A send waited five
  seconds for another sender's lock and then went ahead without it, so a
  run's background flush and a `cig crash send` typed meanwhile could both
  file, and against GitHub the same report could be filed twice. It now waits
  up to two minutes, and when the lock is still held the report stays queued
  for the next send. Within one process the lock is re-entrant: a flush no
  longer stalls five seconds on its own lock for every report.
- **Fixed: the same failure reported twice within one second lost a count.**
  A report's id is its time to the second and its fingerprint, so the second
  report overwrote the first in the ashtray. A new report claims a name of its
  own (`<id>-2`, and so on).
- **The test suite can no longer reach a real tracker.** Every cig a test
  starts files into the sandbox's own tracker, background flushes included;
  one started without it could send a test report through an authenticated
  `gh`.
- **Fixed: `proc.shell` dropped a boxed hop's layer.** It gives back the
  layer and the judgement as `proc.run` does (since 1.11.0 a shell hop with
  `apply: "never"` kept its layer without saying where).

## 1.11.2 — 2026-11-05

The box and the guard, hardened after a review of 1.11.1. The keyring
finding was reproduced on a desktop that keeps the tin's key there. The
six fixes and the proxy's rules each have a test that fails without them;
the smaller items are covered by the box and guard tests as they stand.

- **Fixed: a guarded hop could reach the key in the OS keyring.** On Linux
  that keyring is the Secret Service on the session bus, and a boxed hop
  had the bus. While the key may be in the keyring, a guarded hop now gets
  no session bus: the address is not passed on and the bus and systemd's
  private socket are covered. `cig config seal_key file` keeps the bus for
  hops and the key in a file the guard hides.
- **Fixed: a key file named by `CIG_SEAL_KEY_FILE` outside the key folder
  was readable by a hop**, which was also told where it was. It is covered
  and the variable is not passed on.
- **Fixed: a hop on the registry network could swap the proxy's socket**
  for a link to another socket on the machine, which the forwarder would
  then have connected to. The socket lives under the run's `proxy/`, read
  only inside the box whether or not the guard could be made.
- **Fixed: an isolated hop could declare an undo through the burn
  protocol** that cig would later run outside the box. A hop with a network
  of its own gets no `CIG_JOURNAL`.
- **Fixed: a kept layer's record sat in the layer's own folder,** which
  the hop could write, so a planted record could keep a layer a dead cig
  left behind. Records live under the run's `kept/`.
- **Fixed: a kept layer was swept by the next `cig run`.** The sweep of
  dead runs' layers took kept ones too, so `cig box apply` found nothing
  once any other script had run. Only layers a run never got to apply are
  swept now.
- **The proxy:** a name or `*.suffix` in `allow_hosts` means port 443
  (`host:port` for any other); a name admitted by a wildcard that resolves
  to loopback, a private or a link-local address is refused; a host a hop
  asked for is printed with control characters masked.
- **Smaller:** the box's relay and init are non-dumpable once the user
  namespace's maps are written, the forwarder too; descriptors a library
  left without close-on-exec close at the hop's exec; `/etc/resolv.conf`
  is covered with `/dev/null` instead of an empty file in a folder the hop
  could write; the guard's read-only remount keeps the mount's own flags
  (a home mounted `noatime` or `nodev` no longer turns the guard away).
- **Said plainly in BURN.md:** the guard keeps the tin read-only and the
  key out of reach, and the box keeps the pack; a hop that reaches other
  services you run can act through them. Neither is a sandbox for the rest
  of the machine.

## 1.11.1 — 2026-11-05

- **Fixed: a boxed hop's timeout fires.** The box's relay and init (1.11.0's
  PID namespace) inherited the standard library's exec-status pipe and held
  it until the hop ended, so `spawn` returned only then and the hop's
  timeout never fired; cig-orchestrator's suite caught it the same hour.
  Both now put the child-exit signal back to its default and close every
  descriptor above stderr once they have forked, and the forwarder's own
  stdio goes to `/dev/null`.

## 1.11.0 — 2026-11-05

The first half of the box for untrusted code (#106, steps 1, 2 and 6): the
PID namespace, the network, kept layers.

- **`box` takes a map.** `{network, allow_hosts, pidns, apply}`; `box: true`
  is as it was.
- **The PID namespace** (on by default with the box). The hop is pid 2 under
  an init of cig's, the namespace's processes alone in `/proc`; it cannot
  see, signal, trace or read cig. Each process dies with its parent, so a
  cig that dies takes the namespace with it, and a layer is applied only by
  a live cig after the hop; the layer a dead cig left is dropped by the next
  `cig runs`, which says so. `pidns: false` keeps the machine's view.
- **The network.** `off`: a namespace with `lo` alone and an empty
  resolver. `registry`: the same, with one way out through a forwarder on
  `127.0.0.1:38080` to cig's CONNECT proxy, which allows `allow_hosts` (a
  name, `*.suffix`, `host:port`), counts the bytes, and refuses and records
  the rest (`E771`; events under the run). Isolation asked for where the
  box cannot be made is refused (`E777`), not fallen back from.
- **Kept layers.** `apply: "never"` holds the layer back (`E780`; the hop's
  result carries `layer`); `apply: "ask"` asks at the terminal and keeps
  away from one. `cig box list`, `cig box apply <run> <hop>` (a run of its
  own, unburnable), `cig box discard <run> <hop>`; an unburn of the run
  drops its kept layers.
- **Fixed: a child run comes in whole.** 1.10.0 kept a child's record and
  journal but not its objects, and refused `cig unburn <child>` (`E714`),
  so a cig inside a hop that wrote outside the parent's pack was no longer
  undone by the parent's rollback. From 1.11.0 the take-in moves the
  child's objects into the tin (checked against their names), re-seals its
  sealed objects under this machine's key, relocates and re-signs its
  journal and records it in the ledger; a child unburns on its own, the
  compensation through the burn protocol is claimed again, and `E714` is
  retired.
- **`cig tin mac <file> --label <l> [--check <hex>]`.** A keyed MAC under a
  subkey of the tin's key derived for the caller's label: what another tool
  (cig-orchestrator's trust store) signs its records with. A hop in the box
  cannot make one under the tin's key, since the key folder is empty there.
- **The `finding` family, `E870`–`E899`.** The codes cig-orchestrator's
  guard raises for what it finds in someone else's code, registered here so
  `cig explain` and doctor know them.

## 1.10.0 — 2026-11-05

The headline of the tin's protections (#105, L1): the tin read-only to the
scripts it protects, while they run.

- **The tin guard.** A boxed hop on Linux sees the state directory
  read-only and the key folder empty: the state root bound over itself and
  remounted read-only in the box's own mount namespace, after the hop's
  layers and the inbox were bound writable underneath, and an empty tmpfs
  over the key folder (made before the hop, so none can be planted). A hop
  that rewrites or deletes a tin object or a journal gets `EROFS`. `tin_guard`
  is `auto` (boxed hops, wherever the kernel allows; one note, `E712`, where
  it does not), `on` (every hop, boxed or not, in the same namespaces
  without the overlay, and a refusal where the guard cannot be made) or
  `off`; `CIG_TIN_GUARD=0` is off for one run. `cig doctor`'s tin block
  gains a `guard` line, tried rather than guessed.
- **The inbox and child runs.** The one place a guarded hop may write. A cig
  started inside the hop has it as its own state root, with a key file of
  its own and the parent's settings copied in, so `cig run` inside a boxed
  task (cig-orchestrator's, for one) keeps working. When the hop ends its
  runs are taken in as children of the run: listed under it (`cig runs
  <id>`), `parent` on their records, their journals re-signed under this
  machine's key. A child's changes reached the pack through the hop's layer
  and are in the parent's journal with their before-images, so a child keeps
  its record and journal, not its objects, and is unburned through its
  parent (`E714`). Anything else left in the inbox is dropped with a note
  (`E713`).

## 1.9.0 — 2026-11-05

The second of the tin's protections (#105): a record scripts cannot rewrite.

- **The journal is signed.** Format 3 links each line to the one before it
  with an HMAC-SHA256 under a subkey of the tin's key (`journal-mac`) instead
  of a plain hash, so a script that rewrites a journal and recomputes its
  chain cannot make it verify (`E760`). A run under another machine's key
  (a parcel, a key since replaced) reads as *signed by another key*, not as
  tampering: `cig unburn --accept-unsigned` restores it, its objects still
  checked by hash (`E708`). `cig config journal_sign off` keeps writing
  format 2 for anyone who needs older cigs to read new runs; an older cig
  that meets format 3 refuses it by its number (`E711`).
- **The ledger.** One line per run in the keys directory, apart from the
  tin, each MACed under its own subkey (`ledger-mac`) over the line before
  it: where every run's journal ended, when it was unburned, pruned,
  forgotten or brought in by a parcel, each line naming the tin it
  witnesses so that two state directories beside one key keep separate
  accounts. It catches what a per-journal chain
  cannot: a journal cut short, or an older copy swapped in (`E709`). `cig
  runs --prune` is recorded, so it stays quiet; a run removed by hand gets
  one calm note (`E710`), and `cig runs --forget <id>` stops it. `cig tin
  head` prints the ledger's head to keep anywhere else; `cig tin verify
  --head <value>` checks against it, and `cig tin verify` walks the ledger's
  own chain.

## 1.8.0 — 2026-11-05

The first of the tin's protections (#105): the record that lets you undo a
run is kept private, and the key that seals it is moved out of reach. Nothing
to set up, and nothing to notice on a normal machine.

- **The state directory is owner-only.** `~/.cigscript` is created `0700`, set
  explicitly rather than from the umask, and an older one readable by other
  users is tightened to owner-only. A state directory other users can
  write, or one owned by someone else, is refused on a terminal (`E707`) with
  the one command that fixes it; unattended (CI, a container) it warns once
  and carries on, so a build is never broken by a surprise. `cig config
  tin_perms warn` makes it always a warning, `off` stops the check.
- **The key lives apart from what it opens.** The fallback key file moves out
  of the tin into the OS config directory (beside the state root when
  `CIGSCRIPT_HOME` is set), so a copy of the tin no longer takes the key with
  it; an existing `tin/seal.key` is migrated once. `CIG_SEAL_KEY_FILE` names
  it outright for CI and headless use.
- **One key never does two jobs.** The stored secret is a master key, and each
  use derives its own subkey from it with HKDF-SHA256 under a label
  (`tin-seal` for sealing; the MAC labels are reserved for the signed journal
  and ledger). Objects sealed before this (`CIGSEAL1`) still open; new ones are
  `CIGSEAL2`, sealed with the derived subkey.
- **Carry the key between machines.** `cig tin key export` writes it wrapped
  with a passphrase (Argon2id, then XChaCha20-Poly1305), and `cig tin key
  import` puts it back, so a restored backup can open your sealed objects.
- **The key cannot be read out of cig's memory.** Once a key is loaded, cig
  sets `PR_SET_DUMPABLE` to 0 on Linux (and `PT_DENY_ATTACH` on macOS), which
  blocks same-user `ptrace`, `/proc/<pid>/mem` and core dumps. It resets for
  every program cig starts, so hops are unaffected, and the box still works
  after a seal: its child makes itself dumpable again inside its own user
  namespace before writing its maps (a non-dumpable process cannot open its
  own `/proc/self/uid_map`), which the exec would do anyway. `CIG_ALLOW_DEBUG=1`
  skips the protection for contributors debugging cig, with a note on every
  run (`E715`).
- **`cig doctor` shows the tin's protection** in one block: whether the state
  directory is private, where the key is and that it is out of the tin,
  whether a hop could read it from memory, and a one-time reminder to back the
  key up when sealed objects exist and it was never exported (`key_reminder`).

## 1.7.1 — 2026-10-29

**Nothing of yours in a report** (#103), and the reporter debugged against
what 1.7.0 shipped. Reports sent the full working directory, so a client's
or a project's name in a folder reached a public issue; paths inside a
message, a bundle or a handed-in report could too. Every route is now an
allowlist of shapes.

- **Privacy** (#103). The working directory travels as its shape, never its
  names: the placeholder of the run's mapping (`root0`, `out/d1/D2/d3`), or
  `~/d1/D2` and `/d1/d2` when no run is in progress (a panic, a handed-in
  report). The command line keeps only the words cig knows (its
  subcommands, flags, configuration keys and values, versions, error codes,
  numbers) and gives everything else a shape: `cig run <script>`, `<path>`,
  `<run>`, `<flag>`, `<arg>`; `cig report` bundles do the same with their
  `args`. Every string in a report goes through the run's mapping: a path
  it has seen is its placeholder, anything else shaped like a path or a
  file name gets one too, a field named for a path (`cwd`, `path`, `file`,
  `script`) is mapped whole, a command line (`command`, `args`, `cmd`) is
  reduced as above, globs are mapped component by component; a location in
  cig's own source and cig's own file names stay. The bundle's journal,
  diagnostic, diagnosis and intents are mapped the same, its script and
  working directory too, and its state directory says `~/.cigscript` or
  `<custom>`. `cig crash submit` anonymises what another tool hands in the
  same way (what cig cannot tell from a plain word, a task's or a project's
  name, is the tool's; cig-orchestrator 1.1.1 does). The body itself is an
  allowlist of fields: the ashtray's bookkeeping (queue, issue,
  announcement) never travels, and `cig crash show` prints exactly the body
  that would. The anonymising happens before the fingerprint is taken, so
  one bug hit in two differently named folders is one issue.
- **No false alarm from a path touched twice.** The rollback tripwire judged
  every journal entry against its own before-state, so a folder made then
  deleted in one run, a file rewritten then removed, or a hop's tree
  deleted after it, tripped on every failed run though the pack was back
  as it was. Each path is now judged once, by the state before the first
  op that touched it (the later before-states are the run's own
  intermediate states), with a path named two ways (from the working
  directory by the script, whole by a hop's effect) counted as one.
- **`cig unburn` runs the tripwires too.** A later rollback had none: a
  restore that put a mode bit back wrong went unnoticed. The rollback
  tripwire and the tin sample now run after an unburn as after a run's own
  rollback; the unburn's outcome stays what it was.
- **A typed `cig crash flush` sends now.** A report in its backoff after two
  failed tries was skipped with `nothing to send yet` when the person typed
  the command; typed, the flush is a request for now. The background's
  pass still honours the backoff.
- **Big reports fit an issue.** The rollback tripwire lists twenty-five
  mismatches and counts the rest (a run over 300 files made a 100 KB report
  that GitHub's 65,536-character limit would have refused on every retry);
  a body past 60,000 characters is cut back, the details first, then the
  repro's script, seeds and stubs, and says where the whole report is.
- **Links in a repro.** A link's relative target was mapped as a path from
  the working directory and landed under `out/`, dangling; it stays
  relative to the link, mapped through the link's directory.
- **Nested pack roots.** A hop's file under `pack { "./q", "./q/a" }` was
  journaled once per root that saw it, so the rollback removed it twice and
  the repro's stub wrote it twice; one effect, journaled once.
- Tests: `a_report_never_contains_a_path_component_of_the_users_folder`,
  `a_crash_report_cwd_is_a_placeholder`,
  `a_path_touched_twice_does_not_trip_the_rollback_tripwire`,
  `cig_unburn_runs_the_rollback_tripwire`,
  `a_typed_flush_sends_a_report_waiting_for_its_retry_time`,
  `a_report_with_many_mismatches_lists_twenty_five_and_counts_the_rest`,
  `a_relative_link_target_stays_relative_in_the_repro`,
  `a_hop_under_nested_roots_is_journaled_once`; unit:
  `a_body_past_the_issue_limit_is_cut_back`, `redaction_rules` extended.

## 1.7.0 — 2026-10-29

**The tool reports its own bugs** (#101): never the person's. cig notices
when it is at fault, including bugs nobody saw, saves the report locally,
builds an anonymised repro from the journal and checks that it reproduces,
files it (or adds to the issue already open for it) with no typing, and
tells the person who hit it when the fix ships. `docs/REPORTS.md` is the
whole pipeline; `SECURITY.md` says what travels.

- **Whose fault.** Only cig's own failures are reported: a panic (`E901`),
  an internal error (`E900`), a tripwire (`E902`). A `cough`, a runtime or
  type error in the script, a failed hop, a usage error are the script's or
  the person's business and are never reported.
- **Tripwires.** After the work, cig checks its promises, never changing the
  run's outcome: every path a rollback restored is read back against the
  journal (bytes re-hashed, mode, link target, absence); the journal on disk
  is re-read (chain intact, as many entries as written, the kernel's head);
  up to three tin objects the run refers to are re-hashed; the first eight
  files a box applied are hashed against the layer. A broken promise is a
  report and one line: `tripwire: cig noticed something it got wrong; a
  report is queued (cig crash show <id>; cig explain E902)`.
- **The ashtray.** Every report is written to `~/.cigscript/ashtray/` before
  anything is sent (`crashes/` from before 1.7.0 is read too); a run never
  waits on the network. At the end of a command, anything waiting and due
  goes in the background through `cig crash flush --quiet`; a failed send
  keeps the reason and a retry time on the report (the next run, then five
  minutes, half an hour, two hours, twelve, a day), one sender at a time.
  `cig crash list` shows each report as local, pending, failed with its
  reason, or filed with its issue; `cig crash flush` sends what is waiting.
- **One setting.** `reports = ask | always | never` governs every kind
  (`crash_reports` is the older name, read when `reports` is not set).
  `ask`, the default, shows the report once in a terminal and remembers the
  answer; `always` files without asking and says so in a line; `never`
  keeps reports local; under CI with nothing set, `never`.
- **A verified, anonymised repro** travels with every report that has a
  journal to build from: placeholder paths that keep depth, extension, a
  leading dot, a capital letter and a non-ASCII character (`root0/D1/F3.txt`),
  bytes generated from the recorded hash (equal files stay equal), each hop
  a stub shell script doing what the journal saw, the hop's command never
  copied. It is run in a sandbox and attached only when it shows the same
  finding, then shrunk one op at a time while it still does. The report's
  own text names paths by their placeholders.
- **One issue per bug.** A fingerprint (kind, location, the message without
  its numbers) opens one issue, labelled by kind and area, with a stats block
  in its body (count, versions, OSes, first and last seen, smallest verified
  repro). A repeat updates the block; a comment comes only with a new
  version, a new OS or a smaller repro.
- **The loop closed.** A filed report remembers its issue; `cig update
  --check` asks whether it is closed and which release's notes name it, and
  says once: `a bug you reported (#N, what it was) is fixed in X: cig update`.
  The humidor hint (a pinned script on a version with a known fixed bug) is
  not here yet.
- **One pipeline for the family.** `cig crash submit --origin <tool> --repo
  owner/name --file report.json [--now]` hands another tool's report into
  the ashtray under cig's setting, redaction and routes; cig-orchestrator
  1.1.0 sends its own through it.
- **`cig report <run> --send`** files a run's bundle the same way, as a
  report labelled `report`; an explicit `never` sends nothing.
- The curl route sends `Content-Type: application/json` (noted on #25).
  Doctor shows the ashtray.

## 1.6.3 — 2026-10-29

- **The box does not nest, and says so before the run.** overlayfs refuses
  an upper directory that sits on an overlay, so a boxed hop whose state
  directory is inside another box's layer (a cig a boxed task starts, as
  cig-orchestrator's own suite did), or on a container's layer (Docker's
  overlay2 root), could not be made, and the fallback said only `errno 22`
  at the mount. The plan and the `E763` fallback now name the overlay the
  layers would sit on and the way out (a `CIGSCRIPT_HOME` on a plain
  filesystem: a tmpfs, a volume).

## 1.6.2 — 2026-10-29

Two things cig-orchestrator's suite found running on 1.6.1, where a cig home
sits inside the pack of an outer run.

- **A rollback stopped at a directory it could not read.** A hop-created tree
  holding a mode-0 directory (overlayfs's work directory of a boxed hop that
  died, or a `chmod 000`) failed its removal with `Permission denied`, and
  every directory above it stayed too. The rollback opens the modes and
  removes the tree whole, as `cig runs --prune` learned to in 1.6.1: what a
  hop made unreadable is still the hop's to lose.
- **An interrupted boxed hop left its layers under the run.** They were
  never the pack's (a hop that dies has its layer dropped), and the
  unreadable directory inside them was in the way of anything walking the
  home (cig-orchestrator's suite could not remove its own work directory).
  `cig unburn` removes them with the rollback, and every `cig run` sweeps
  them first for any run that is not alive, so nothing unreadable stays
  under the home.

## 1.6.1 — 2026-10-29

A debugging pass over everything 1.4.3 to 1.6.0 shipped, adversarial
scenario by scenario against the installed binary, each gap closed with a
test that fails on 1.6.0.

- **The box with `cwd` inside the pack fell back.** The working directory
  handed to the box was the hop's `cwd` as written (`"p"`), and the child
  had already entered it when the overlay was mounted, so `chdir` looked
  for `p/p` and refused (`errno 2`): every boxed hop with a relative `cwd`
  ran on the tin and said so. The directory is made absolute before the
  fork. The box tests now fail, not shrug, where the machine can make a box
  (`unshare -Urm true` works, overlayfs is there, kernel 5.11 or later):
  on 1.6.0 they passed through the fallback.
- **A folder a boxed hop emptied and made again was gone after the run.**
  An opaque directory in the layer was applied as the delete alone; it is
  the delete, then the directory itself, then its entries.
- **A boxed hop left its layers under the run.** overlayfs makes the work
  layer's inner directory unreadable (mode 0), where `remove_dir_all`
  stopped: the layers stayed, and `cig runs --prune` could not remove the
  record. The modes are opened and the tree removed, after an applied hop
  and a dropped one alike; the parcel skips a `box/` directory a crash left.
- **A boxed hop's `touches_sealed` was ignored.** Its writes were journaled
  as plain; the before-bytes of a file under those globs are sealed now, as
  on the tin.
- **A boxed build wrote its whole `target/` through the journal.** Hop
  watching never looks into `.git`, `node_modules`, `target`, `.venv` and the
  other build and dependency trees; the box applied and journaled every file
  a hop put there (3,000 object files: 3,001 ops and fifteen times the
  wall-clock of the same hop on the watch). Those trees are bound through
  the overlay from the real root now, so what a hop writes there lands as it
  always did and is never journaled; a tree that is not there before the hop
  is made through the box like the rest.
- **A `compensate` line from a hop without a `pack { }` was dropped.** The
  hop's own undo needs no pack; it is journaled and runs on rollback. A
  `write`, `delete` or `create` claim without a pack is said and dropped
  (`E761`), there being nothing to judge it against.
- **An undo that said a lot hung the rollback.** `protocol::run_command`
  piped the undo's stdout and never read it: 64 KiB filled the pipe and
  both sides waited for ever (a run killed at exit 143). Both pipes are
  drained on threads while the undo runs, and the report quotes the first
  200 characters of its last stderr line rather than the whole of it.
- **`proc.pipe` took `touches` and kept nothing.** The pipeline recorded
  its `touches` in the plan and the journal but never watched the pack, so
  a failing burn after a pipeline that rewrote a file could not restore it.
  The pack is watched around the whole pipeline exactly as around one hop
  (before-bytes to the tin, created files removed on rollback, writes
  outside reported), every stage gets `CIG_JOURNAL`, `touches` without a
  pack is `E757` as for a hop, and `box` on a pipeline is refused (`E400`)
  rather than quietly ignored: several processes cannot share one box, and
  `proc.shell("a | b", {box: true})` boxes the same thing as one hop.
- **A missing seal key was replaced behind the user's back.** With the key
  file gone (or the keyring entry), a new key was made on first use, and
  every sealed object and snapshot became unopenable for good, the report
  blaming "a byte was changed". Where anything sealed depends on the key, no
  new one is made: a restore refuses naming the key and where it was
  (`E703`), a run that would seal says so and keeps the change irreversible
  (`E757`), and the message says what to do (put the key back, or move the
  sealed objects away to start over). With the keyring set and only a key
  file present, the file is used rather than a fresh keyring key made.
- **A parcel written from an imported run lost the way back.** Its manifest
  named the importing machine's paths while the journal named the original
  machine's, so a third machine could map nothing. The manifest carries the
  imported run's own map (`prior`), and the import composes the two; a
  journal B appended to after its import (an unburn, a give-back) names B's
  paths too, and both read through one map.
- **The parcel read every file into memory to hash it**, on writing and on
  import; both stream now.
- **A tree snapshot re-read and recompiled `.cigseal` for every file**, up
  every directory above it. Each directory's list is compiled once and
  reused while the file is unchanged.
- **Idle scan workers spun.** A worker with nothing queued yielded in a
  loop, a core each, while another read a wide directory; they wait now.
- **`cig pin` and `E309` did not know the hop options.** `touches_sealed`
  and `fs.write_text(path, text, {sensitive: true})` arrived in 1.5.0 and
  `{box: true}` in 1.6.0; a script pinned below them is caught before it
  runs, and `cig pin` writes the version they need.
- **A changed last journal line was restored from.** The chain covers every
  line but the last, which nothing follows; the record's `journal_head`
  covers that one, and `cig runs <id> --verify` said so, but `cig unburn`
  checked the chain alone. A head that does not match the record refuses the
  unburn as a broken chain does (`E760`, `--force` to proceed knowingly).
- **`cig tin gc --sealed-orphans` without the key** would have taken every
  sealed object for one nothing opens, referred to or not. It refuses until
  the key is there (`E703`); nothing is removed.
- A dead condition in the git-sourced restore (a stand-in object was chosen
  by a check that could never be true) is removed; the behaviour is the one
  the comment described.

## 1.6.0 — 2026-10-28

- **The box** (#85). `proc.run(cmd, args, {box: true})` runs the hop over a
  copy-on-write layer on the pack: on Linux, in its own user and mount
  namespaces with each root mounted as overlayfs over itself (the real root
  the read-only lower layer, an upper directory under the run taking every
  write). A hop that fails (or exits outside its contract) has its layer
  dropped: nothing of it ever reached the pack, whatever the pack's size and
  whether or not `touches` named anything. A hop that succeeds has its layer
  applied as native burns (writes, deletes, mkdirs, whiteouts read as
  deletes, an opaque directory as a replaced one), each journaled with its
  before-state, so the run is unburnable like any other; the plan line says
  `(boxed)`. Where the box cannot be made (no unprivileged user namespaces,
  a kernel before 5.11, macOS, Windows, the BSDs) the hop runs on the tin as
  usual and the run says so (`E763`); the plan says so before the run. The
  reflink clone for macOS and Windows is not made yet: there the box falls
  back, and says so.
- **Hop watching that scales** (#84). The scan of a pack is read on every
  core (up to eight threads), kept compact (one arena of relative paths and
  entries of a few dozen bytes, sorted by path, about 60 bytes an entry),
  and compared with the scan after the hop in one merge walk; the scan after
  reads no directory whose modification time is unchanged and old enough
  for that to mean something, it only stats what is in it. `watch_cap` is a
  memory guard now, five million entries by default (where 1.4 stopped at
  50,000 and left what a hop created past that point in place); the rule at
  the cap is unchanged, nothing that existed is removed. Measured in
  `docs/FINDINGS.md`.
- **The parcel** (#86). `cig parcel <run>` writes `<run>.cigparcel`: the
  run's record, journal and after-state, every snapshot, tin object, recipe,
  chunk and sealed object its journal refers to, the bytes of every blob
  git held for it (carried whole), and a manifest naming each file's
  SHA-256, the cig that wrote it, the pack's roots and the working
  directory. `cig unparcel <file> --root name=path ...` checks every file
  against the manifest before it writes anything (a changed byte refuses the
  whole parcel), needs every root mapped to a place here (`--show` lists
  them; `--cwd` when the working directory cannot be told from the roots),
  refuses sealed objects this machine's key does not open unless
  `--allow-sealed-missing`, places the objects in the tin and the run among
  the runs, and records in the run's record where it came from and how its
  paths map. The journal is never rewritten, so its chain still verifies;
  `cig runs <id>` says `imported`, and `cig unburn <id>` works here with the
  usual drift check against this machine's files. `E762` names a refusal.
- **The burn protocol** (#89). Every hop a real run starts gets
  `CIG_JOURNAL`, a file it may append JSON lines to: `write`, `delete` and
  `create` say what it changed (with the hash of the bytes before, and where
  it kept a copy of them), `compensate` says how to undo it (a command, no
  shell). The kernel never trusts a hop's word about bytes it can check: a
  reported path outside the pack is refused (`E752`), a `create` the scan
  saw before the hop is dropped, a claim about a file the tin kept is
  checked against the tin, and a change not under `touches` becomes
  reversible only when the tool kept the bytes and they hash as claimed
  (`(reported by the hop)` in the record); the rest stays irreversible with
  the reason (`E761`). A reported compensation is journaled like a block's
  and runs on rollback and `cig unburn`, from the directory it names, with
  `CIG_RUN_ID` set. cig is the first speaker: a `cig run` a hop started
  appends its own undo, `cig unburn <its run>`, so the parent's rollback
  puts it back through its own exact journal. `docs/PROTOCOL.md` is the
  contract, with the lines in Python, Node and bash.

## 1.5.0 — 2026-10-28

- **The tin in chunks** (#82). A file of 64 KiB or more under `touches` is
  cut into content-defined chunks (FastCDC: 16 KiB at least, 64 KiB on
  average, 256 KiB at most), each an object named by its own hash, and the
  file becomes a *recipe* (`tin/recipes/<sha256>`): the ordered chunks, the
  hash and the size of the whole. A one-byte change stores the chunk it
  landed in, not the file again; an insert moves one boundary. A restore
  checks every chunk against its name and the whole against the hash the
  journal recorded, and refuses (writing nothing) on a missing or corrupt
  chunk. `cig tin` reports what is stored next to what the kept files would
  take; `gc` keeps every chunk a live recipe names. What a rollback
  displaces into the tin is chunked the same way, so a hop's output that is
  the original with one change shares every other chunk with it. Objects a
  1.4 cig wrote (large files kept whole) restore as they always did.
- **Sealed: the tin encrypted at rest for secrets** (#83). A file the tin
  keeps that is a secret is sealed: XChaCha20-Poly1305 in the STREAM
  construction (no crypto of our own), a megabyte a segment, every segment
  authenticated and the last one marked, so a byte flipped, a tail cut off
  or another key refuses the restore and writes nothing. Sealed objects are
  named by a random id and never shared, so two equal secrets stay two
  objects that tell nothing about each other; the journal keeps the
  plaintext hash, so the bytes are checked on the way back. What counts as a
  secret: a built-in list of names (`.env*`, `*.pem`, `*.key`, `id_rsa*`,
  `credentials*`, `*secret*`, `.npmrc`, `kubeconfig`, `*.kdbx`, and more), a
  pack root's `.cigseal` (the same shape as `.cigignore`), a hop's
  `touches_sealed: [...]`, and `fs.write_text(p, t, {sensitive: true})`;
  the `seal` setting widens it to `all` or turns it off with `never`. The
  key lives in the OS keyring (Secret Service, Keychain, Credential
  Manager), made on first use; where there is none, in
  `~/.cigscript/tin/seal.key`, readable by its owner alone (`seal_key =
  file` makes that the rule). A run's own snapshots of secrets are sealed
  the same way, inside tree snapshots too, and what a rollback displaces
  from a sealed file stays sealed. The plan says `(sealed)`; `cig tin`
  counts sealed objects apart; `cig tin verify` opens every one (`--quick`
  looks at the shape); `cig tin gc --sealed-orphans` clears objects the key
  cannot open any more.
- **Git blob reuse** (#87). A file under `touches` that git already holds,
  tracked and clean against the index (the bytes on disk hash to the blob
  the index names), is referenced from the repository's object store
  instead of copied into the tin: the journal records the repository, the
  blob and our own SHA-256, and the restore reads the blob back through
  `git cat-file`, checks it against that hash and refuses other bytes. The
  run pins every blob it refers to under `refs/cig/runs/<id>` (one tree
  naming them all) so a `git gc` after a rebase cannot take them; `cig runs
  --prune` drops the pin with the record. A dirty or untracked file goes to
  the tin as before; a repository the run cannot pin in is copied too. Git
  is only ever read, the pin aside. `(git)` in the record names the keeper.
- **The hash chain** (#88). Journal format 2: the first line carries the
  hash of the run's id and every later line the hash of the line before it
  as written; `run.json` records the head when the record is saved.
  `cig runs <id> --verify` walks the chain, compares the head with the
  record and checks every snapshot and tin object a rollback would need.
  `cig unburn` refuses a journal whose chain is broken (`E760`) unless
  `--force`. A format 1 journal is read as it always was and gains no
  chain. This is tamper evidence, not secrecy: whoever can write the
  journal can recompute the chain, unless the head is kept somewhere they
  cannot write.

## 1.4.3 — 2026-10-28

- **Changes outside `touches` are reported once per folder** (#90). A hop
  that deleted a thousand-file folder it had not named produced a thousand
  `E757` lines, one per file, and buried the two that mattered. The files
  under one top-level folder are now one line: how many, the smallest
  directory that covers them, the one glob that would have kept them, and a
  few of them as examples; `cig runs <id>` lists every one. A lone file is
  still named itself.
- **`cig unburn <id> --give-back` can be previewed** (#91). `--give-back
  --dry-run` lists each file the rollback moved into the tin, with what the
  tin holds for it, what is at the path now and whether that is still what
  the rollback left, and changes nothing. A path changed again since the
  rollback is refused without `--force`, as a rollback over a later edit is
  (`E704`), and the preview says so.

## 1.4.2 — 2026-10-28

- **A burn can carry a name** (#80): `burn ("deploy") { } unburn { }`, or
  `burn (s, name) { }` with a state map, any expression that is a string.
  The plan, the run record and a rollback name the burn by it instead of by
  its line: `deploy is NOT undone: its compensation failed: …`, where a tool
  written in CigScript used to be quoted by a line of its own source.
  Without a label the line stands in, worded once (`the burn at line 12 was
  not undone: its compensation failed: …`).
- **A `touches` glob written with a leading `?` may match nothing without a
  word** (cig-orchestrator #48): `?yarn.lock` is a file the project may not
  have yet, not a typo; the `?` is not part of the glob, and a file created
  under it is kept like any other.
- Each warning about a hop's watch is printed once; 1.4.0 said the ones from
  before the hop twice.

## 1.4.1 — 2026-10-28

- **A link a hop makes is the pack's entry, wherever it points.** 1.4.0 judged
  a hop-created link by where it led, so one pointing out of the pack was
  reported as a write outside the pack (`E752`) and left in place on
  rollback. It is judged by where it sits: rollback removes it, and what it
  points to is never touched.

## 1.4.0 — 2026-10-28

Found by two passes over everything 1.3.0 and 1.3.1 added, the second an
outside one over hop watching and the tin; every fix has a test on the
platforms that can run it. The minor number moves for three things a user
can see: `cig unburn <id> --give-back`, the pack lock (`E759`) and the
`watch_cap` setting.

- **A rollback removes nothing that existed before the run** (#71). Hop
  watching reads a pack up to a cap; past it a file first seen after the hop
  could not be told from one the scan never reached, and rollback removed
  it. Now a scan that stopped at the cap says so up front, journals nothing
  as created, and asks the disk before it calls a file deleted. The cap is
  the `watch_cap` setting (50,000 entries). A link that leads out of the
  pack is a door, not a part of it: nothing behind it is walked or
  journaled, what a hop writes through it is reported as outside the pack
  (`E752`), and a rollback never removes a path whose real place is
  outside the pack.
- **A rollback destroys nothing it did not put there** (#72). Hop watching
  cannot tell the hop's bytes from a save made while it ran, so a file a
  hop entry's rollback removes or rewrites goes to the tin first, the
  record says so, and `cig unburn <id> --give-back` puts it back (and moves
  what is there now to the tin in turn, so the step is as reversible as the
  rollback was). A file the hop left that changed again after the hop ended
  is left alone, with `--force` for the old bytes on purpose. Two runs on
  one pack would roll back each other's work: a run takes the pack's lock,
  and a second run (or an unburn) on the same or an overlapping pack is
  refused with `E759`, naming the holder. A cig a hop starts (`cig run
  inner.cig` as a task) shares its parent's pack, since the parent waits
  for it; every hop now sees the run's id as `CIG_RUN_ID`.
- **The tin cannot be poisoned** (#73). A file changing while it was being
  stashed left an object that did not hash to its name, and every later
  stash of that content reused it. The copy is hashed as it is written and
  named by what arrived; an object already there is trusted only when it
  hashes to its name, and replaced when it does not.
- **`cig tin gc` during a hop keeps what the hop stashed** (#74). The run
  lists the objects it is about to depend on in its directory before any
  exists under its name, and `gc` reads that list.
- **A folder a hop replaced with a file comes back as the folder** (#75),
  with what was in it, the file gone to the tin; **an empty folder a hop
  deleted comes back** (#76), with its mode.
- **A `touches` that matches nothing is said** (#77): before the run, when
  the whole list covers no file, with the nearest glob that would (one glob
  among several matching nothing is ordinary: a lockfile the project may
  have); in the dry run, as a count beside each glob; and after the run,
  naming the glob that would have kept a file the hop changed outside every
  glob.
- **Links.** A dangling link is watched like any other, so a hop that
  deletes or retargets one is undone; a write through a link to a file
  outside the pack is reported (`E752`) instead of going unseen.
- **Hops.** The timeout covers the hop's output, not only its child: a
  process the child left behind holding the pipes held the hop forever;
  now the hop ends at its deadline (`E554`, naming the stream), the rest of
  its process group with it. `proc.pipe` feeds `stdin` from a thread and
  starts its clock before the first stage, so a first stage that never
  reads its input cannot stop the timeout. On Windows a hop's child joins
  its job object before it runs its first instruction, so what it starts at
  once is in the job too, and a refusal to put it there is said once. The
  resolver is the only word on what starts: a bare name it cannot find is
  `E551`, never a search of the current directory through an empty `PATH`
  entry; with no `PATH` at all the platform's default search is used, and
  on Windows the system directories are searched after `PATH`, as
  `CreateProcess` does, and a Store app's execution alias resolves.
- **Run records.** On Windows a run's start time comes from the kernel, not
  from a PowerShell started for every run (a dry run asks for none); a
  record from another boot with this process's pid no longer passes for
  alive; `run.json` and the tin's objects are synced to disk when written;
  the record carries the pack and how many files the rollback moved into
  the tin, and `cig runs <id>` lists them, with `(put back)` beside the
  entries a rollback restored.

- **A copy onto its own name in another case emptied the file** (#66). The
  case-only exception 1.3.1 added to the same-file guard let `fs.cp` through
  as well, and a copy truncates its destination before it reads its source.
  The exception now belongs to `fs.mv` alone, and it asks the directory, not
  the link count: the destination's spelling must be absent from the
  listing, which is what a case-insensitive filesystem looks like. So a
  directory renames across case too (#67), and a symlink is no longer
  renamed over its own target (#68).
- **Rolling back a case-only move deleted the file.** The move back cleared
  the source name first, which on APFS and NTFS is the file itself, and the
  destination's snapshot, the same file again, was restored after it. A move
  between two spellings of one name is journaled as the move alone now, and
  moved back without clearing anything.
- **A hop's own `PATH` chooses its program again** (#69). Since 1.3.0 the
  resolver searched the parent's `PATH`, so `{env: {PATH: ...}}` started the
  parent's binary with no error. It searches the `PATH` the child will see.
  On Unix it also asks what `execvp` asks, whether this process may run the
  file, instead of reading the mode bits; reads a relative `PATH` entry from
  the hop's working directory; and keeps the name the script typed as
  `argv[0]`. On Windows a path program without an extension is completed
  through `PATHEXT` before the bare file is tried, so `./gradlew` starts
  `gradlew.bat`, and the C runtime's quoting is used only for a native
  `.exe` or `.com`.
- **A partial rollback is finished by a plain `cig unburn`** (#70). The
  entries a rollback put back are stamped in the journal, so the next
  `cig unburn <id>` retries what failed and leaves the rest as it is; the
  record lists the failures after a manual unburn too. `--force` restores
  everything again, as before. A compensation that fails leaves the ops it
  covered standing, and the report says `not undone` of them instead of
  `compensated`.
- **E758 reads every component** of a path, in either separator, and knows
  `com0`, `lpt0`, the superscript digits, `conin$` and `conout$`; the kernel
  refuses a computed device name with or without a `pack`.
- **Windows restores.** A read-only file is swapped without the wait meant
  for a held-open one, and a failed swap leaves no staging file behind; a
  relative symlink target is read from the link's own directory when a
  restore decides between a file link and a directory link.
- **macOS durability.** `sync_all` already is `F_FULLFSYNC` on Apple
  targets, so 1.3.0 added nothing there; the fallback a filesystem that
  refuses it needs, `fsync`, is now a real one.
- `ps` is asked with `LC_ALL=C` and `TZ=UTC` on macOS and the BSDs, so a
  run's start time reads the same from any shell; `clean_env` keeps the
  Windows variables programs expect (`TEMP`, `LOCALAPPDATA`, `PROGRAMFILES`
  and the rest); `install.ps1` no longer ends the caller's shell on an error
  under `irm | iex`, takes a path with brackets literally, and writes the
  user `PATH` through the registry so `%VAR%` entries stay unexpanded.

## 1.3.1 — 2026-10-27

- **`cig unburn` after a run on Windows.** A directory's fingerprint read
  sizes and times from the directory listing, which NTFS refreshes only when
  a file's last handle closes, so a run that had just finished could read as
  changed a moment later and `unburn` refused it (`E704`, the same entry
  count on both sides). The fingerprint and the tin's scan read each file
  itself now. Found by cig-orchestrator's suite. (#64)
- **An apostrophe reaches an MSYS program.** Git's `bash`, `sh` and `perl`
  parse their own command line, where a bare `it's` loses its quote and `*`
  globs; an argument with such a character is quoted the way the C runtime
  reads it, which both parsers agree on. (#63)
- **A case-only rename is a rename.** `fs.mv("readme.md", "README.md")` on a
  case-insensitive filesystem (APFS, NTFS) was refused as a move onto itself;
  it renames now, and only two names for one file that differ in more than
  case (hard links) stay refused. (#62)

## 1.3.0 — 2026-10-27

- **One resolver finds a hop's program.** `proc.run`, `proc.which`, every
  `proc.pipe` stage and the shell behind `proc.shell` agree on what starts:
  a name with a separator is a path against the hop's `cwd` on every
  platform; a bare name is searched on `PATH` with `PATHEXT` on Windows,
  so `npm` is `npm.cmd`; System32's `bash.exe` (the WSL launcher) and
  `wsl.exe` are never chosen for `bash` or `sh`. (#42)
- **`proc.shell` on Windows** runs under `sh -c` when an `sh` is on PATH
  (Git for Windows, MSYS2) and otherwise under `cmd /d /s /c` with the line
  reaching cmd as written; the plan line names the shell. (#43)
- **Windows: a file another program holds open comes back.** A restore
  that cannot rename over a held-open file (an editor, a scanner, an
  indexer without delete sharing) retries for a moment, then writes the
  content back in place and says so; when even that is refused the run
  stays `rollback_incomplete` with the program's hold named and the
  `cig unburn` that finishes the job. (#44)
- **Windows: a timeout ends the whole process tree.** Every hop's child is
  put in a Job Object (`KILL_ON_JOB_CLOSE`); a timeout terminates the job,
  grandchildren holding the pipes included, and cig dying takes the tree
  with it, the way the process group does on Unix. (#45)
- **Windows device names are refused up front.** `con`, `prn`, `aux`,
  `nul`, `com1` to `com9` and `lpt1` to `lpt9`, with any extension, are
  devices on Windows: a literal one is `E758` in `cig check`, an error on
  Windows and a warning elsewhere (the script will not run there), and the
  kernel refuses a computed one on Windows before it is journaled, where
  1.2 failed mid-burn with `E702 Incorrect function`. (#48)
- **The tin keeps what a file is.** A symbolic link a hop retargets,
  replaces or deletes comes back as the link it was, with or without
  `touches` (`(link kept)` in the record); a `chmod` by a hop is seen,
  although it changes neither size nor time, and put back where the file
  was in the tin; a modified file comes back with the modification time it
  had, from the tin and from a native snapshot alike. A read-only file
  under `touches` is stashed like any other. (#41)
- **A dead run never reads as `running` on a reused pid.** The record keeps
  when its process started (`/proc` ticks on Linux, `ps -o lstart` on macOS
  and the BSDs, the creation time on Windows), and a run counts as alive
  only when a cig with that start time holds the pid. (#46)
- **Durability says what each platform does.** Every flush on macOS is
  `F_FULLFSYNC`, which reaches the drive where `fsync` stops at its cache;
  on Windows the directory that gained a snapshot or an entry is flushed
  through a backup-semantics handle where NTFS allows it. BURN.md has the
  table. (#47)
- **Linux assets are static musl builds** (`x86_64`, `aarch64`, and `armv7`
  as `linux-arm`): they run on any glibc, on Alpine, and on Android under
  Termux, where 1.2.1's glibc 2.39 binary would not start. Windows on ARM
  (`windows-aarch64.exe`) and FreeBSD x86_64 (built in a VM) join the
  matrix, and `workflow_dispatch` builds the whole matrix without
  publishing. (#40, #49)
- **`install.ps1`.** A PowerShell installer for Windows: picks the x86_64
  or ARM64 asset, checks the checksum and the attestation, installs to
  `%LOCALAPPDATA%\Programs\cig` and offers to add it to the user PATH;
  `irm … | iex` reads its options from `CIG_*` variables. (#49)
- **Attestations checked at install.** `install.sh` and `cig update` run
  `gh attestation verify` when `gh` is installed and say `attested`; the
  checksum stays the floor. `install.sh` maps `armv7l` and `armv6l`, knows
  FreeBSD, and says so on Android. (#49)
- **`cig update` with a `gh` that is not logged in** falls back to the
  public API through curl instead of failing. (#35)
- **The suite runs where cig runs.** CI tests Ubuntu and macOS on both
  architectures, Windows x86_64 and ARM, Alpine as root (musl, BusyBox),
  and FreeBSD in a VM; the Ubuntu job also runs the suite in release mode,
  where inlining changes the frames a crash report keeps. The portability
  probe lives in `tests/portability/` and runs on every OS in the matrix,
  a `FAIL` line failing the job. The two tests that lock a directory with
  `chmod` step aside as root and say so; `ps -ww` reaches past the BSDs'
  line cut; the symlink rollback has a Windows port. (#50)
- **Docs.** LANGUAGE.md describes the pack as it is (scope, since 1.1),
  not as planned; LEXICON.md says what of the foreign script has landed and
  what the burn protocol still adds; one word per idea for the tin's next
  steps, in LEXICON.md and the roadmap: the box is the overlay, the parcel
  is the export, sealed is encrypted at rest, pressed is write-once. (#51,
  #52)

## 1.2.1 — 2026-10-27

- **A read-only file is snapshotted like any other.** 1.2.0 opened every
  snapshot for writing to flush it (the Windows fix of #26), which Unix
  refuses when the copy carries a read-only mode: a tree holding a tin
  object or a `.git/objects` entry could not be removed or replaced under a
  burn (`E702`, permission denied). The flush now opens read-only on Unix
  and lifts the read-only attribute around the flush on Windows.
- **Release assets for Intel macOS build again.** The release job asked for
  the retired `macos-13` runner and waited on it forever; 1.2.0 shipped
  without `cig-v1.2.0-macos-x86_64`. It asks for `macos-15-intel` now.
- **The read-only rediagnosis test fingerprints files, not directories.**
  On Windows a directory's modified time moved under it between the run
  and the check, twice in four runs; the property it guards (`cig doctor
  <run>` writes nothing) is about files, and a difference now names them.

## 1.2.0 — 2026-10-27

The pin, the humidor, the tin, and crash reports that put the run back.

- **Crash reports name the function.** A release build keeps its symbol
  names (`strip = "debuginfo"`, about 0.7 MB more binary), so the backtrace
  in a report reads `cigscript::interp::…` instead of `<unknown>`. The
  report keeps every frame of cig's own code, never the panic hook itself,
  the one `std` or `core` frame our code called into when the panic came
  from a library, and a closure inlined into a `std` frame under LTO.
  `CIG_INTERNAL_PANIC=eval` and `CIG_INTERNAL_PANIC=after-burn` join `=1`
  as the reporter's test hooks. (#23)
- **A crash mid-run offers to put its burns back.** The crash prompt reads
  the run's journal from disk and, before asking about the report, asks
  whether to roll the reversible burns back (`crash_rollback = ask`, the
  default); `always` does it unasked, `never` and a run without a terminal
  print the `cig unburn <run>` line instead. The report records
  `rolled_back`. (#24)
- **The pin.** A script says which cig it was written for: `# cig 1.1`
  under the shebang (any 1.1.x; `1.1.2` exactly; `>=1.1.2`), or a
  `.cig-version` file for a whole project. When the installed cig does not
  satisfy it, `run`, `--dry-run`, `check`, `light` and `chains` are handed
  to that version from the humidor and the report says so; with no such
  version at hand the run is refused (`E807`), never lit on the wrong cig.
  `cig pin <file>` writes the pin. (#22)
- **The humidor.** `~/.cigscript/humidor/<version>/cig`: other releases,
  fetched on demand and verified against their checksum (and the release
  attestation where `gh` is installed) before they are ever run. `cig
  versions` lists the shelf, `add`, `remove` and `prune` tend it; a
  `YANKED` file in the repository keeps a range pin off a bad version. (#22)
- **The since table and the trial.** Every builtin and clause knows the
  release it arrived in: `cig check` warns (`E309`) when a pinned script
  uses something newer than its pin allows, and `cig pin` infers the
  lowest version a script needs. Before a run on a cig a script has not
  been proved on, its plan here and its plan on its last good version (the
  newest run that went through, from the run history) are compared op by
  op: identical plans run here, different plans run on the proved version
  with the difference printed, and a run that fails here after burns that
  all came back is tried once more on the last good version. Never after an
  irreversible op. `trial = auto | always | never`, `--trial`,
  `--no-trial`. (#22)
- **`cig.version()`, `cig.os()`, `cig.arch()`, `cig.run_id()`.** A script
  can read the cig it runs under and the id of its own run, so a tool
  written in CigScript (cig-orchestrator) checks the cig it was handed and
  prints its own `cig unburn` line. (#22, cig-orchestrator FINDINGS)
- **Records know their format.** `run.json`, `after.json` and the first
  line of `journal.jsonl` carry `format: 1`. A newer cig reads older
  formats; an older cig refuses a newer one by its number (`E808`) and
  `cig unburn` hands the run to the cig that wrote it. (#22)
- **The tin.** A hop can say which files it may change (`proc.run(cmd,
  args, {touches: ["src/**"]})`); their before-bytes are kept outside the
  project, one object per distinct content, before the child runs, and a
  file it modified or deleted comes back on rollback, byte for byte and
  hash-verified, where it was listed as irreversible before. A same-size
  edit that puts the mtime back is seen by the hash. `cig tin [du|verify|gc]`.
  A `.cigignore` at a pack root, and the usual build and dependency trees,
  are never watched. `touches` without a pack is `E757`. (cig-orchestrator #18)

## 1.1.2 — 2026-10-24

Found by building [cig-orchestrator](https://github.com/otmof-ops/cig-orchestrator),
a tool written in CigScript that runs a project's existing scripts.

- Hop watching journals the directories a script creates inside the pack,
  not only the files, so a rollback or `cig unburn` removes `build/out/`
  instead of leaving it empty.
- `fs.glob("*")` no longer lists an empty string (the directory itself);
  `fs.glob("./scripts/*")` matches what `fs.glob("scripts/*")` does and keeps
  the `./` on its results; a pattern without `**` walks no deeper than its
  own components, so `*` at the top of a project no longer reads all of
  `node_modules`.
- A `;` may follow a block statement: `if c { }; x`, `burn { }; x`.

## 1.1.1 — 2026-09-28

The hardening round: 1.1.0 attacked from every side, the failures that
reproduced fixed, each with a row on the wall and a test named after it.

- Kernel: `after.json` fingerprints directories (names, kinds, sizes,
  mtimes), so a file added to a directory the run created is a change and
  `unburn` refuses with `E704` instead of removing the directory with the
  file in it. The pack check resolves symlinks before judging a path; a link
  inside the pack that points outside is outside, and the refusal says where
  the write would have landed. A journal whose last line a crash cut short
  loads up to the cut; `unburn` says so and restores what came before.
- Hops: stdin is written from its own thread beside the two readers (a child
  echoing 8 MB back deadlocked). SIGINT, SIGTERM and SIGHUP are forwarded
  to every live child process group before cig ends (a Ctrl-C left the child
  running, orphaned in its own group). `proc.pipe` no longer fails a
  pipeline because an upstream stage died of SIGPIPE when its consumer closed
  early (`yes | head -1`); the stage reports `closed_early` and `signal`. A
  missing or non-directory `cwd` is `E550`, naming the directory, not `E551`
  blaming the command.
- Language: brackets, parentheses and blocks nested deeper than 5,000 levels
  are `E208`, a diagnostic, instead of a stack overflow; a value that
  contains itself prints `…` at depth 512 instead of overflowing; a UTF-8
  byte-order mark at the top of a file is skipped instead of `E103`.
- Diagnostics: a source line longer than 120 characters is shown as a window
  around the caret with `…` at the cuts.
- Kernel, second round: `fs.cp` and `fs.mv` refuse a destination that is the
  source itself (the copy truncated the file to nothing and reported success)
  or lies inside it. A move the operating system refused (into its own
  subdirectory, onto a non-empty directory, a trailing slash) is marked
  undone in the journal instead of being "moved back" by rollback over the
  untouched source. A cross-device move is rolled back by copying, and the
  only copy is kept when a move back fails. A file with other hard links is
  restored in place, so the other names see the old bytes too. Setuid,
  setgid and sticky bits survive the snapshot and the restore, and a restored
  directory tree keeps the mode of its root. A named pipe, socket or device
  is refused (`E702`) instead of hanging the snapshot. What the automatic
  rollback could not restore is recorded on the run (`rollback_incomplete`,
  listed by `cig runs <id>`), and `cig unburn` checks it can record itself
  before restoring anything. A damaged or renamed run record no longer
  hides the run: it is listed as `damaged`, its journal is found where it
  is, and it can be unburned. A dead run's pid reused by another program no
  longer reads as `running`.
- Compensations: the `compensated` stamp goes on a block's ops only when
  the block completes and its compensation is recorded; a block that fails
  half-way, or a process that dies inside one, leaves them honestly
  irreversible. A block left by `snuff`, `break`, `continue` or `exit()`
  completed its effects and records its compensation (1.1.0 dropped it
  silently, so the undo never ran). A deferred `cig unburn` gives the
  compensation the run's `args`.
- Pack and ghost: a link inside the pack is followed when a hop's writes
  are watched; the dry run resolves a symlinked directory to the same ghost
  entry as its target; every directory a nested write creates is listed;
  an empty pack root is refused (`E755`) instead of silently meaning the
  whole working directory.
- Language: `-9223372036854775808 / -1` is `E503`, not a crash; `int()`
  refuses a float or numeric string that does not fit instead of
  saturating; floats past sixteen digits print in exponent form so they
  still read as floats; a value that contains itself is refused by
  `json.stringify` and compared without recursing forever; a redeclaration
  reached at run time is a check-family error with the checker's exit code,
  and `args` is a prelude name a script may shadow; a string that runs past
  the end of its line is `E101`; more than 10,000 chained operators are
  `E208`; an invalid `CIG_MAX_STEPS` is `E800`.
- Hops: `ok` and `check` resolve the same whatever their order (the
  contract could vanish depending on key order); an empty `ok` list and an
  empty `sep` are refused; a directory given as the command is named as
  one; `proc.kv` reads `export KEY=value`; `proc.which` resolves a name
  with a slash the way `proc.run` does.
- Chains: `light(steps, {names: [...]})` names the steps of a chain built at
  run time; the narration, the report and the error used to say `step 3`.
- `fs.append_text` creates the parent directory, as `fs.write_text` always
  did; a log under a directory that did not exist yet failed for real after
  a dry run that saw no problem.
- Plan: `env.set` and `env.unset` are labelled irreversible, as `BURN.md` and
  `STDLIB.md` have always said; 1.1.0 labelled them reversible although the
  kernel restores nothing for them.
- CLI: a malformed invocation exits 3 like every other usage problem; a
  script larger than 64 MiB, or a device like `/dev/zero`, is refused
  (`E801`) instead of read forever, and `E801` now carries the path for
  doctor; `cig crash send` honours `crash_reports = never`; the update
  downgrade refusal is a coded `E806`.

- Docs: the narrative pages (`DESIGN.md`, `SMOKE.md`, `LANGUAGE.md`,
  `CHAINS.md`, `BURN.md`, `DOCTOR.md`, `SCIENCE.md`, the README's burn-model
  table and the `cig language` legend) say what 1.1.0 does; the last claims
  from before the Hammer update (a dry run that cannot read its writes, a
  self-lighting chain that fails at depth 32, "no `finally` yet", packs as
  something that was cut) are gone.

## 1.1.0 — 2026-09-27

The "Hammer" update: built from an external adversarial read of 1.0.0 and
delivered from its own package (`HAMMER.md`), one pull request per seam
(#1 to #9); the package's manifest carries the state of each deliverable.
Sixteen of its eighteen deliverables ship here; foreign scripts and the
browser playground are the next update, as the package itself frames them.

### Language
- **`finally`.** `try { } ashtray e { } finally { }`, or `try { } finally { }`
  with no `ashtray`: the block runs whatever happened (a normal exit, a caught
  or uncaught error, `snuff`, `break`, `continue`, `exit()`); its own signal
  wins, otherwise the pending one carries on with its payload. `finally` is
  still usable as a map key or member name, like every keyword.
- **The step budget.** Every statement and loop iteration is a step; ten
  million by default (`--max-steps N` on `run` and `light`, `CIG_MAX_STEPS=N`,
  `0` disables). A loop that never ends now ends: `E515` *your loop never
  ends*, pointing at the `while`, and doctor reads the condition (`true`, so
  only a break can end it). Burns before the budget ran out are rolled back.

### Kernel
- **The ghost filesystem.** In a dry-run the pretend writes live in an
  in-memory overlay and every read consults it before the disk (`fs.read_*`,
  `fs.exists`, `fs.is_*`, `fs.size`, `fs.modified_ms`, `fs.list`, `fs.glob`,
  `json.load`, `csv.read`, `hash.sha256_file`). A chain whose step 2 reads
  step 1's write now passes `--dry-run` with the disk untouched. A simulated
  delete or move leaves a tombstone: a later read is `E520`, naming the op
  that removed it, and doctor points at the plan. A simulated `fs.cp`,
  `fs.mv` or `fs.rm` of a path that exists nowhere fails in the plan as it
  would for real. `burn unlit` never enters the ghost.

### The pack and compensations
- **`pack { "./build" }`** declares the scope every native write must stay
  in: literal paths outside it are refused by the checker (`E750`), computed
  ones by the kernel (`E751`), the plan prints the pack, and one pack per
  script, first (`E753`). Hops inside a pack are watched: the files a child
  created are journaled as reversible and removed on rollback, files it
  modified or deleted are listed as irreversible with the detail, and
  writes outside the pack are reported (`E752`), never hidden.
- **`burn (s) { } unburn { }`**: the compensation for what the kernel cannot
  see. Journaled with its state map when the block completes; run on
  rollback here or by `cig unburn` later, from the journal alone (so it may
  use only its state, modules and builtins: `E754`). Hops inside show as
  `compensated`, not `irreversible`.
- The plan tags every op with the chain and step that own it
  (`[release/build]`); a chain that lights itself is `E604` with the loop.

### Hops
- **The boundary holds.** `proc.run` keeps one call shape and gains the
  rules: exit codes are a contract (`ok: [0, 1]`, `check` is `[0]`) and a
  code outside it is `E553` naming the command, the code, the contract and
  stderr's last line; every child runs in its own process group and a
  timeout kills the group, SIGTERM then SIGKILL after `grace_ms` (`E554`,
  with how much it had written); a child killed by a signal is `E555`, not
  a `-1` result; output is decoded explicitly (`encoding`: strict UTF-8,
  `lossy`, `latin1`, `utf-16`) and bad bytes are `E557`; a program that is
  not there is `E551`, one that may not be executed `E552`. Children get
  `NO_COLOR=1` and `CIG_RUN_ID`; `clean_env` starts from a documented
  minimum.
- **Parsing verbs.** `proc.text`, `proc.lines`, `proc.json`, `proc.csv` and
  `proc.kv` read stdout only under the contract `[0]` and fail at the hop
  with `E556`, quoting the first 200 bytes of a bad shape.
- **`proc.pipe`** connects stages without a shell, one group, one timeout,
  every stage checked and the failing stage named. **`proc.shell`** is the
  shell, by name; `cig check` warns (`E308`) when one is smuggled through
  `proc.run("sh", ["-c", built])`.
- **Retries are idempotence-aware.** A chain retry rolls back what the
  failed attempt burned first (the journal marks those ops undone and
  `unburn` skips them), and a step whose attempt ran a hop is not retried
  unless `retry_irreversible: true`.
- `E603` is retired in favour of `E553`; the ashtray value is unchanged.

### Fixed
- A deleted or overwritten symlink now rolls back as a symlink with its
  original target, dangling or not, including links inside a restored
  directory. Writing through a link records the file the bytes land in, so
  that file is restored too. In 1.0.0 the journal could not snapshot a link at
  all and refused the burn with `E702`.
- A run whose process died mid-burn was invisible: status `running`, zero
  burns, nothing from `doctor`. It is now shown as `interrupted`, counted from
  the journal, reported by `cig doctor` (`E706`) and offered for `cig unburn`
  under `--fix`.
- `-9223372036854775808` (`i64::MIN`) parses; the magnitude without the sign
  is `E104` with a hint.
- A chain failure points at the step as written, not at the `light()` call,
  and never at `file:0:0` when lit from the CLI; the message also names the
  line the underlying error was raised on.
- A rollback that failed half-way through restoring a file could remove the
  live file first. Files and directories are now staged beside the path and
  swapped in.
- `fs.exists` sees a dangling symlink, so `if fs.exists(p) { fs.rm(p) }` works.

### Added
- A property test for rollback: random op sequences (writes, appends,
  deletes, moves, copies, mkdirs) over random trees with regular files, modes
  and live and dangling symlinks; the tree after rollback must be identical to
  the tree before, content, names, modes and link-ness included.
- Journal durability: snapshot, snapshot directory and journal entry are
  synced to disk before the effect. Measured at about 1 ms per journaled op
  (see `docs/BURN.md`).
- An allocation ceiling (256 MiB, `CIG_MAX_ALLOC` to change it): `repeat`,
  `*` on strings, padding, and `fs.read_text`/`fs.read_lines`/`json.load`/
  `csv.read` of an oversized file are refused with `E514` instead of aborting
  the process.
- **Unburn knows what changed since.** A finished run records the state of
  every path it touched (`after.json`); `cig unburn` compares it with the
  disk and refuses with `E704` when a file changed since, naming the later
  run that touched it when there is one, so runs are put back newest first.
  `--force` overrides; `--dry-run` shows a *changed since* column beside each
  entry; a run from before after-state records says "unknown" and is allowed.
- `cig unburn` checks every snapshot and moved file before touching anything
  (`E703`), refuses a second rollback of the same run (`E705`), and takes
  `--force` for both; `--dry-run` lists the problems it found.
- Reserved error-code sub-ranges: E51x runtime, E52x ghost filesystem, E55x
  hops, E70x kernel and journal, E75x folds and packs, E80x usage, E85x
  updater and doctor. New codes: `E514`, `E515`, `E520`, `E703`–`E706`.
- `run.json` records the pid of the run.
- The error-code registry is data: `errors/registry.toml` is the one place a
  code is defined, with its family and kind, which of the four kinds of no it
  is (the lexicon's vocabulary), where it arises, its ranked causes each with
  a named read-only probe and a remedy, and its related codes. `cig explain`
  renders it, `--json explain` prints the nodes, `cig explain --schema` prints
  the JSON Schema for a diagnostic, and `docs/ERRORS.md` and
  `docs/diagnostic.schema.json` are generated from it. `tests/registry.rs`
  fails when the source emits a code the registry lacks, when the registry
  holds a code nothing emits (unless tagged `planned`), when a page is
  incomplete, or when the generated docs are stale; the explain pages are
  golden-tested so wording cannot regress silently.
- Doctor fires on the emit hook. Under every reported diagnostic, doctor
  walks the code's ranked causes, runs the read-only probe for each (stat,
  mode bits, PATH, the journal, the run records; never a write, never the
  network) and says the one sentence it is allowed: *I think X, because I
  checked Y and found Z*, then the fix, then what to check if that is not it.
  Nothing confirmed: one line. Nothing to check: silence. 80 ms budget.
  `--no-doctor` or `CIG_DOCTOR=0` gives the bare diagnostic, byte for byte.
  In `--json` the diagnosis is a field. `cig doctor <run>` diagnoses a stored
  run's error again, read-only (the run record now keeps the diagnostic).
  `tests/corpus/` pins the words for every probe. `docs/DOCTOR.md`.
- `--plain` / `CIG_PLAIN=1`: the same codes, spans, hints and evidence
  without the banner or the hallway phrases; the manual's name stands in.
  Golden-tested as a strict subtraction of the themed output.
- Diagnostics carry a `subject` field in `--json`: the path, program or run
  id the message is about.
- `cig check --deny-warnings` for CI: exit 2 when there are warnings.
- **The wall, and the invitation to break it.** The README's "Break it"
  section and the wall: every cheat tried so far, what happened, and the
  test named after it; `tests/docs.rs` refuses a row whose test does not
  exist, and `tests/wall.rs` holds the rows nothing else covered.
- **`cig report <run>`: the bundle you attach.** One redacted JSON file
  (home paths `~`, secret-shaped values removed, file contents never
  included) with the run, the journal and its before-states, the intents,
  the diagnostic, doctor's diagnosis run again, and the install facts. The
  bug that does not crash is now as easy to send as a panic.
- Issue templates for a cheat that worked (four fields) and a coined term
  (the manual's name required), a pull-request template that asks for the
  test named after the cheat, and the `cheat` and `coined-a-term` labels.
- **The voice, everywhere.** The branding statement and the four kinds of
  no on the README, a hallway column in the lexicon table, the tone
  section in `docs/DESIGN.md`, hallway names with the manual's word attached
  in `BURN.md`, `LANGUAGE.md`, `CHAINS.md`, `STDLIB.md` (hops) and the CLI
  `--help` (`unburn: put the world back the way it was, newest op first
  (rollback)`). Hints reshaped to what to type next where they described
  the problem instead. `docs/LEXICON.md` is the source of truth.
- The usage layer carries its codes: `E801` cannot read script, `E802` state
  directory unavailable, `E803` no such run, and `E805` (no `gh` or `curl` at
  all) is told apart from `E806` (the transport failed).

## 1.0.0 — 2026-09-26

First public release.

### Language
- One syntax: `roll`, `stick`, `pull`, `pack`, `snuff`, `exhale`, `cough`,
  `try`/`ashtray`, `burn`, `burn unlit`, `chain`, plus plain `if`/`else`,
  `while`, `for`/`in`, `break`, `continue`, `and`/`or`/`not`. Keywords may be
  used as member names and map keys.
- Values: null, bool, 64-bit int with checked arithmetic, float, UTF-8 string
  with `${}` interpolation and raw `'...'` form, list, insertion-ordered map,
  closures, chains.
- Operators: arithmetic, comparison, `??`, `?.`, `..` ranges, `>>` pipeline,
  compound assignment, indexing with negative offsets, method calls on
  strings, lists and maps.
- Errors carry a stable code, kind, message, line and any keys from a coughed
  map; everything is catchable except `exit`.

### Kernel
- Every library function declares an effect. Write, process and environment
  effects are refused outside a `burn` block, statically where visible and at
  run time always.
- `cig run` journals each burn with before-state snapshots and rolls back on
  failure; `cig unburn <id>` rolls back a finished run; `--no-rollback` opts
  out. `cig run --dry-run` simulates every burn and prints the plan without
  writing anything, not even a run record. `burn unlit` records intents.
- Run records under `$CIGSCRIPT_HOME/runs/<id>/` (default `~/.cigscript`).

### Chains
- `chain name { step, step }` declares an ordered list of sticks;
  `light(chain, opts?)` runs them with timing, retries, value passing and a
  report, stopping at the first failure. `cig chains <file>` lists them,
  `cig light <file> <chain>` runs one under the same dry-run and rollback
  rules as everything else.

### Standard library
- `fs`, `path`, `json`, `text` (regex and templates), `proc` (no shell, timeouts,
  no pipe deadlocks), `time`, `hash`, `math`, `env`, `csv`, `log`; globals
  `len`, `str`, `int`, `float`, `bool`, `type_of`, `range`, `keys`, `values`,
  `entries`, `assert`, `exit`, `stdin`, `light`; 64 methods on strings, lists
  and maps.

### Tooling
- `cig check` with name resolution, stick reassignment, `snuff`/`break`
  placement, module member typos and effect placement, with `did you mean` hints.
- Stable error codes E1xx to E9xx, `cig explain <code>`, generated `docs/ERRORS.md`.
- Crash reports: written locally on a panic, redacted, shown in full by
  `cig crash show`, filed only when you say yes; `crash_reports = ask|always|never`.
- `cig update` (SHA-256 verified, atomic swap, no downgrades, no untrusted
  install directories), `cig doctor --fix`, `install.sh` with a dependency
  preflight and no sudo, `cig config`, `--json` on every command, stable exit codes.

### Licensing
- Apache-2.0 code (canonical text), CC BY 4.0 documentation, CC0 1.0 examples,
  NOTICE, TRADEMARKS.md, a contributor licence agreement, THIRD-PARTY-NOTICES.md,
  REUSE.toml with SPDX headers, SECURITY.md.
