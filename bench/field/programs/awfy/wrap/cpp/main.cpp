// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//
// Are We Fast Yet, the suite's own C++, as one process doing one job.
//
//   main NAME SIZE [ROUNDS]
//
// Makes the suite's class for NAME, runs its inner loop with SIZE, and prints `NAME SIZE: ok`. A wrong result
// prints what it got and ends with status 1. With ROUNDS the work is done that many times on one instance,
// each round timed by `std::chrono::steady_clock` (monotonic, nanoseconds), and the times go to standard
// error when the last round is done.
//
// The suite's sources are compiled as they are, from the folder the suite was fetched into: suite.toml puts
// SRC/benchmarks/C++/src on the compiler's include path (CPLUS_INCLUDE_PATH). The suite builds four files
// (harness.cpp, deltablue.cpp, richards.cpp, memory/object_tracker.cpp); this file stands in for harness.cpp
// and includes the other three, so that one compiler command makes the program. Nothing of the suite is
// copied into this file.
//
// The suite's build says `-ffp-contract=off -std=c++17`. The two lines below say the first to gcc and to
// clang in the source, where a processor has a fused multiply-add (NBody's result is held to the last digit);
// C++17 is what both compilers take when nothing is said.
#if defined(__clang__)
#pragma STDC FP_CONTRACT OFF
#elif defined(__GNUC__)
#pragma GCC optimize("fp-contract=off")
#endif

#include <any>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <iostream>
#include <string>
#include <vector>

#include "benchmark.h"

// With ONLY_HEADER, ONLY_CLASS and ONLY_<Class> on the compiler's command line this is one program of the suite,
// the way anybody builds a program of theirs; without them it holds all fourteen.
#ifdef ONLY_HEADER
#include ONLY_HEADER
#else
#include "bounce.h"
#include "cd.h"
#include "deltablue.h"
#include "havlak.h"
#include "json.h"
#include "list.h"
#include "mandelbrot.h"
#include "nbody.h"
#include "permute.h"
#include "queens.h"
#include "richards.h"
#include "sieve.h"
#include "storage.h"
#include "towers.h"
#endif

#if !defined(ONLY_HEADER) || defined(ONLY_DeltaBlue)
#include "deltablue.cpp"              // NOLINT(bugprone-suspicious-include)
#endif
#include "memory/object_tracker.cpp"  // NOLINT(bugprone-suspicious-include)
#if !defined(ONLY_HEADER) || defined(ONLY_Richards)
#include "richards.cpp"               // NOLINT(bugprone-suspicious-include)
#endif

namespace {

const char* const NAMES[] = {"Bounce",   "CD",      "DeltaBlue", "Havlak",
                             "Json",     "List",    "Mandelbrot", "NBody",
                             "Permute",  "Queens",  "Richards",  "Sieve",
                             "Storage",  "Towers"};

#ifdef ONLY_CLASS
#define AS_TEXT(word) #word
#define TEXT_OF(word) AS_TEXT(word)
Benchmark* make(const std::string& name) {
  return name == TEXT_OF(ONLY_CLASS) ? new ONLY_CLASS() : nullptr;
}
#else
Benchmark* make(const std::string& name) {
  if (name == "Bounce") { return new Bounce(); }
  if (name == "CD") { return new CD(); }
  if (name == "DeltaBlue") { return new DeltaBlue(); }
  if (name == "Havlak") { return new Havlak(); }
  if (name == "Json") { return new Json(); }
  if (name == "List") { return new List(); }
  if (name == "Mandelbrot") { return new Mandelbrot(); }
  if (name == "NBody") { return new NBody(); }
  if (name == "Permute") { return new Permute(); }
  if (name == "Queens") { return new Queens(); }
  if (name == "Richards") { return new Richards(); }
  if (name == "Sieve") { return new Sieve(); }
  if (name == "Storage") { return new Storage(); }
  if (name == "Towers") { return new Towers(); }
  return nullptr;
}
#endif

[[noreturn]] void refuse(const std::string& why) {
  std::fprintf(stderr, "%s\nusage: main NAME SIZE [ROUNDS]\n  NAME is one of:", why.c_str());
  for (const char* name : NAMES) {
    std::fprintf(stderr, " %s", name);
  }
  std::fprintf(stderr, "\n");
  std::exit(2);
}

int32_t count(const char* text, const char* what) {
  const size_t length = std::strlen(text);
  bool digits = length > 0 && length <= 9;
  for (size_t i = 0; digits && i < length; i += 1) {
    digits = text[i] >= '0' && text[i] <= '9';
  }
  const int32_t value = digits ? std::atoi(text) : 0;
  if (value < 1) {
    refuse(std::string(what) + " is not a whole number above 0: " + text);
  }
  return value;
}

// The suite's results are of these kinds; another kind is named rather than printed.
std::string text_of(const std::any& value) {
  if (const auto* v = std::any_cast<int32_t>(&value)) { return std::to_string(*v); }
  if (const auto* v = std::any_cast<int64_t>(&value)) { return std::to_string(*v); }
  if (const auto* v = std::any_cast<uint32_t>(&value)) { return std::to_string(*v); }
  if (const auto* v = std::any_cast<size_t>(&value)) { return std::to_string(*v); }
  if (const auto* v = std::any_cast<bool>(&value)) { return *v ? "true" : "false"; }
  if (const auto* v = std::any_cast<double>(&value)) { return std::to_string(*v); }
  return std::string("(a value of the kind ") + value.type().name() + ")";
}

// What a failed run got: the class is asked once more, outside every timed round. A class that has its own
// inner loop does not answer here; it has said what it got itself.
[[noreturn]] void wrong(const std::string& name, int32_t size, Benchmark* bench, const char* problem) {
  std::string got = "(its own loop does not give it back)";
  if (problem != nullptr) {
    got = std::string("(") + problem + ")";
  } else {
    try {
      const std::any answer = bench->benchmark();
      if (answer.has_value()) {
        got = text_of(answer);
      }
    } catch (...) {  // NOLINT(bugprone-empty-catch)
      // kept as it is
    }
  }
  std::fflush(stderr);
  std::cout.flush();
  std::printf("%s %d: wrong result %s\n", name.c_str(), size, got.c_str());
  std::fflush(stdout);
  std::exit(1);
}

}  // namespace

int main(int argc, const char* argv[]) {
  if (argc < 3 || argc > 4) {
    refuse("two or three words are needed");
  }
  const std::string name(argv[1]);
  Benchmark* const bench = make(name);
  if (bench == nullptr) {
    refuse("no program of the suite is named " + name);
  }
  const int32_t size = count(argv[2], "SIZE");
  const bool timed = argc == 4;
  const int32_t rounds = timed ? count(argv[3], "ROUNDS") : 1;

  std::vector<int64_t> times;
  times.reserve(static_cast<size_t>(rounds));
  for (int32_t round = 0; round < rounds; round += 1) {
    bool ok = false;
    bool failed = false;
    std::string failure;
    const auto start = std::chrono::steady_clock::now();
    try {
      ok = bench->inner_benchmark_loop(size);
    } catch (const std::exception& e) {
      failed = true;
      failure = e.what();
    }
    const auto end = std::chrono::steady_clock::now();
    times.push_back(std::chrono::duration_cast<std::chrono::nanoseconds>(end - start).count());
    if (failed) {
      wrong(name, size, bench, failure.c_str());
    }
    if (!ok) {
      wrong(name, size, bench, nullptr);
    }
  }
  delete bench;

  std::cout.flush();
  std::printf("%s %d: ok\n", name.c_str(), size);
  std::fflush(stdout);
  if (timed) {
    for (int32_t round = 0; round < rounds; round += 1) {
      std::fprintf(stderr, "round %d %lld\n", round + 1,
                   static_cast<long long>(times[static_cast<size_t>(round)]));
    }
  }
  return 0;
}
