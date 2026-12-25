# env.example.sh: what common.py asks for. Copy to env.sh and fill in for the machine.
export CIG=/path/to/release/cig                 # the binary measured; cig-cherry and cigcompile beside it
export CIGCOMPILE=/path/to/release/cigcompile   # for the bytecode listings
export COMPUTE=/path/to/cig-script/bench/compute
export OPCODES=/path/to/cig-script/crates/cig-bytecode/src/opcode.rs
export HOME_DIR=/path/to/a/scratch/home         # run in once; holds a `c` folder
export LAUNCH=/path/to/launch                   # drops to a uid and gid and execs: perf needs root, the program must not have it
export VALGRIND=/path/to/valgrind/prefix
export SMALL=                                   # optional: a wrapper that runs a command under a memory and time ceiling
export CPU=4                                    # one performance core
