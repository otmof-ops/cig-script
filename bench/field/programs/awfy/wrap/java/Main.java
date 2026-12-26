// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//
// Are We Fast Yet, the suite's own Java, as one process doing one job.
//
//   java -cp CLASSES Main NAME SIZE [ROUNDS]
//
// Makes the suite's class for NAME, runs its inner loop with SIZE, and prints `NAME SIZE: ok`. A wrong result
// prints what it got and ends with status 1. With ROUNDS the work is done that many times on one instance,
// each round timed by `System.nanoTime` (monotonic, nanoseconds), and the times go to standard error when
// the last round is done.
//
// The suite's classes are compiled from the fetched sources as they are: javac is told where they lie
// (`-sourcepath SRC/benchmarks/Java/src`, which suite.toml gives through JDK_JAVAC_OPTIONS) and compiles the
// fourteen that are named below with everything they use. Nothing of the suite is copied into this file.

public final class Main {
  private static final String[] NAMES = {
    "Bounce", "CD", "DeltaBlue", "Havlak", "Json", "List", "Mandelbrot",
    "NBody", "Permute", "Queens", "Richards", "Sieve", "Storage", "Towers"
  };

  private Main() {}

  private static Benchmark make(final String name) {
    switch (name) {
      case "Bounce":
        return new Bounce();
      case "CD":
        return new CD();
      case "DeltaBlue":
        return new DeltaBlue();
      case "Havlak":
        return new Havlak();
      case "Json":
        return new Json();
      case "List":
        return new List();
      case "Mandelbrot":
        return new Mandelbrot();
      case "NBody":
        return new NBody();
      case "Permute":
        return new Permute();
      case "Queens":
        return new Queens();
      case "Richards":
        return new Richards();
      case "Sieve":
        return new Sieve();
      case "Storage":
        return new Storage();
      case "Towers":
        return new Towers();
      default:
        return null;
    }
  }

  private static void refuse(final String why) {
    System.err.println(why);
    System.err.println("usage: Main NAME SIZE [ROUNDS]");
    System.err.println("  NAME is one of: " + String.join(" ", NAMES));
    System.exit(2);
  }

  private static int count(final String text, final String what) {
    int value = 0;
    try {
      value = text.matches("[0-9]+") ? Integer.parseInt(text) : 0;
    } catch (NumberFormatException e) {
      value = 0;
    }
    if (value < 1) {
      refuse(what + " is not a whole number above 0: " + text);
    }
    return value;
  }

  // What a failed run got: the class is asked once more, outside every timed round. A class that has its own
  // inner loop does not answer here; it has said what it got itself.
  private static void wrong(
      final String name, final int size, final Benchmark bench, final Throwable error) {
    String got = "(its own loop does not give it back)";
    if (error != null) {
      got = "(" + error + ")";
    } else {
      try {
        Object answer = bench.benchmark();
        if (answer != null) {
          got = String.valueOf(answer);
        }
      } catch (RuntimeException e) {
        // kept as it is
      }
    }
    System.out.println(name + " " + size + ": wrong result " + got);
    System.out.flush();
    System.exit(1);
  }

  public static void main(final String[] args) {
    if (args.length < 2 || args.length > 3) {
      refuse("two or three words are needed");
    }
    final String name = args[0];
    final Benchmark bench = make(name);
    if (bench == null) {
      refuse("no program of the suite is named " + name);
    }
    final int size = count(args[1], "SIZE");
    final boolean timed = args.length == 3;
    final int rounds = timed ? count(args[2], "ROUNDS") : 1;

    final long[] times = new long[rounds];
    for (int round = 0; round < rounds; round++) {
      boolean ok = false;
      Throwable failure = null;
      final long start = System.nanoTime();
      try {
        ok = bench.innerBenchmarkLoop(size);
      } catch (RuntimeException | StackOverflowError e) {
        failure = e;
      }
      times[round] = System.nanoTime() - start;
      if (failure != null) {
        wrong(name, size, bench, failure);
      }
      if (!ok) {
        wrong(name, size, bench, null);
      }
    }

    System.out.println(name + " " + size + ": ok");
    System.out.flush();
    if (timed) {
      final StringBuilder lines = new StringBuilder();
      for (int round = 0; round < rounds; round++) {
        lines.append("round ").append(round + 1).append(' ').append(times[round]).append('\n');
      }
      System.err.print(lines);
      System.err.flush();
    }
  }
}
