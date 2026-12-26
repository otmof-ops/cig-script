// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//
// Are We Fast Yet, the suite's own C#, as one process doing one job.
//
//   dotnet Main.dll NAME SIZE [ROUNDS]
//
// Makes the suite's class for NAME, runs its inner loop with SIZE, and prints `NAME SIZE: ok`. A wrong result
// prints what it got and ends with status 1. With ROUNDS the work is done that many times on one instance,
// each round timed by `Stopwatch.GetTimestamp` (monotonic), and the times go to standard error in nanoseconds
// when the last round is done.
//
// The suite's classes are compiled from the fetched sources as they are: `Directory.Build.props` beside this
// file adds them to the build from the folder AWFY_SRC names (all but the suite's own entry point and its Run).
// Nothing of the suite is copied into this file.
#:property Nullable=enable
#:property ImplicitUsings=enable

using System.Diagnostics;
using System.Text;
using Benchmarks;

string[] names =
[
  "Bounce", "CD", "DeltaBlue", "Havlak", "Json", "List", "Mandelbrot",
  "NBody", "Permute", "Queens", "Richards", "Sieve", "Storage", "Towers"
];

if (args.Length < 2 || args.Length > 3)
{
  return Refuse("two or three words are needed");
}

string name = args[0];
Benchmark? made = name switch
{
  "Bounce" => new Bounce(),
  "CD" => new CD(),
  "DeltaBlue" => new DeltaBlue(),
  "Havlak" => new Havlak(),
  "Json" => new Json(),
  "List" => new List(),
  "Mandelbrot" => new Mandelbrot(),
  "NBody" => new NBody(),
  "Permute" => new Permute(),
  "Queens" => new Queens(),
  "Richards" => new Richards(),
  "Sieve" => new Sieve(),
  "Storage" => new Storage(),
  "Towers" => new Towers(),
  _ => null
};
if (made is null)
{
  return Refuse("no program of the suite is named " + name);
}

Benchmark bench = made;
if (!Count(args[1], out int size))
{
  return Refuse("SIZE is not a whole number above 0: " + args[1]);
}

bool timed = args.Length == 3;
int rounds = 1;
if (timed && !Count(args[2], out rounds))
{
  return Refuse("ROUNDS is not a whole number above 0: " + args[2]);
}

long[] times = new long[rounds];
double nanosATick = 1e9 / Stopwatch.Frequency;
for (int round = 0; round < rounds; round++)
{
  bool ok = false;
  Exception? failure = null;
  long start = Stopwatch.GetTimestamp();
  try
  {
    ok = bench.InnerBenchmarkLoop(size);
  }
  catch (Exception e)
  {
    failure = e;
  }

  times[round] = (long)((Stopwatch.GetTimestamp() - start) * nanosATick);
  if (failure is not null)
  {
    return Wrong("(" + failure.Message + ")");
  }

  if (!ok)
  {
    return Wrong(null);
  }
}

Console.Out.Write(name + " " + size + ": ok\n");
Console.Out.Flush();
if (timed)
{
  StringBuilder lines = new();
  for (int round = 0; round < rounds; round++)
  {
    lines.Append("round ").Append(round + 1).Append(' ').Append(times[round]).Append('\n');
  }

  Console.Error.Write(lines.ToString());
  Console.Error.Flush();
}

return 0;

int Refuse(string why)
{
  Console.Error.Write(why + "\nusage: Main NAME SIZE [ROUNDS]\n  NAME is one of: " + string.Join(' ', names) + "\n");
  return 2;
}

static bool Count(string text, out int value)
{
  value = 0;
  foreach (char c in text)
  {
    if (c < '0' || c > '9')
    {
      return false;
    }
  }

  return int.TryParse(text, out value) && value >= 1;
}

// What a failed run got: the class is asked once more, outside every timed round. A class that has its own
// inner loop does not answer here; it has said what it got itself.
int Wrong(string? problem)
{
  string got = problem ?? "(its own loop does not give it back)";
  if (problem is null)
  {
    try
    {
      object? answer = bench.Execute();
      if (answer is not null)
      {
        got = Convert.ToString(answer, System.Globalization.CultureInfo.InvariantCulture) ?? got;
      }
    }
    catch (Exception)
    {
      // kept as it is
    }
  }

  Console.Out.Write(name + " " + size + ": wrong result " + got + "\n");
  Console.Out.Flush();
  return 1;
}
