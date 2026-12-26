// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//
// Are We Fast Yet, the suite's own JavaScript, as one process doing one job (Node and Bun).
//
//   awfy.js NAME SIZE [ROUNDS]
//
// Loads the suite's class for NAME from the fetched sources (AWFY_SRC is the suite's root), runs its inner
// loop with SIZE, and prints `NAME SIZE: ok`. A wrong result prints what it got and ends with status 1.
// With ROUNDS the work is done that many times on one instance, each round timed by `process.hrtime.bigint`
// (monotonic, nanoseconds), and the times go to standard error when the last round is done.
//
// The fetched sources are loaded as they are. Nothing of the suite is copied into this file.
'use strict';

const path = require('path');

const NAMES = [
  'Bounce', 'CD', 'DeltaBlue', 'Havlak', 'Json', 'List', 'Mandelbrot',
  'NBody', 'Permute', 'Queens', 'Richards', 'Sieve', 'Storage', 'Towers'
];

function refuse(why) {
  process.stderr.write(`${why}\nusage: awfy.js NAME SIZE [ROUNDS]\n  NAME is one of: ${NAMES.join(' ')}\n`);
  process.exit(2);
}

function count(text, what) {
  if (!/^[0-9]+$/.test(text) || Number(text) < 1 || !Number.isSafeInteger(Number(text))) {
    refuse(`${what} is not a whole number above 0: ${text}`);
  }
  return Number(text);
}

const args = process.argv.slice(2);
if (args.length < 2 || args.length > 3) {
  refuse('two or three words are needed');
}
const name = args[0];
if (!NAMES.includes(name)) {
  refuse(`no program of the suite is named ${name}`);
}
const size = count(args[1], 'SIZE');
const timed = args.length === 3;
const rounds = timed ? count(args[2], 'ROUNDS') : 1;
if (!process.env.AWFY_SRC) {
  refuse('AWFY_SRC is not set: it names the folder the suite was fetched into');
}

const bench = require(
  path.join(process.env.AWFY_SRC, 'benchmarks', 'JavaScript', name.toLowerCase())
).newInstance();

// What a failed run got: the class is asked once more, outside every timed round. A class that has its own
// inner loop does not answer here; it has said what it got itself.
function wrong(error) {
  let got = '(its own loop does not give it back)';
  if (error !== undefined) {
    got = `(${error && error.message ? error.message : error})`;
  } else {
    try {
      got = String(bench.benchmark());
    } catch (e) {
      // kept as it is
    }
  }
  process.stdout.write(`${name} ${size}: wrong result ${got}\n`);
  process.exit(1);
}

const times = [];
for (let round = 0; round < rounds; round += 1) {
  let ok;
  let failure;
  const start = process.hrtime.bigint();
  try {
    ok = bench.innerBenchmarkLoop(size);
  } catch (e) {
    failure = e;
  }
  times.push(process.hrtime.bigint() - start);
  if (failure !== undefined) {
    wrong(failure);
  }
  if (!ok) {
    wrong();
  }
}

process.stdout.write(`${name} ${size}: ok\n`);
if (timed) {
  let lines = '';
  for (let round = 0; round < rounds; round += 1) {
    lines += `round ${round + 1} ${times[round]}\n`;
  }
  process.stderr.write(lines);
}
