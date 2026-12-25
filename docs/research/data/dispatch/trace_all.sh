#!/bin/bash
# trace_all.sh TRACER [NAME...]: the pairs of sites the fast loop dispatched, for each compute program (raw/edges-NAME.tsv).
# TRACER is dispatches.c compiled (gcc -O2). OFFSET and SLOT are for the binary measured: see README.md.
# The tracer and the program share one core: a stop then costs a third of what it does across two.
set -u
here=$(cd "$(dirname "$0")" && pwd); . "$here/env.sh"
tracer=$1; shift
OFFSET=${OFFSET:-4c9551}; SLOT=${SLOT:-88}
names=${*:-strbuild json-deep deltablue richards strings loop regex-ish words maps csv lists fib dispatch closures json sieve spectral mandel fannkuch nbody trees}
cd "$HOME_DIR" || exit 1
for n in $names; do
  out=$("$SMALL" 1500M 3000 -- taskset -c "${TRACE_CPU:-5}" env -i PATH=/usr/bin:/bin HOME="$HOME_DIR" CIGSCRIPT_HOME="$HOME_DIR/c" \
    CIG_SEAL_KEY=file CIG_REPORTS=never CIG_DOCTOR=0 NO_COLOR=1 CIG_MAX_STEPS=0 CIG_WARM=off CIG_NATIVE=0 \
    "$tracer" "$OFFSET" "$SLOT" "$here/raw/edges-$n.tsv.part" "$CIG" run "$COMPUTE/$n.cig" 2>"$here/raw/edges-$n.log")
  if [ "$out" == "$(cat "$COMPUTE/$n.expect")" ]; then mv "$here/raw/edges-$n.tsv.part" "$here/raw/edges-$n.tsv"; echo "$n ok $(cat "$here/raw/edges-$n.log")"; else echo "$n OUTPUT DIFFERS"; fi
done
