# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
#
# frozen_string_literal: true

# Are We Fast Yet, the suite's own Ruby, as one process doing one job.
#
#   awfy.rb NAME SIZE [ROUNDS]
#
# Loads the suite's class for NAME from the fetched sources (AWFY_SRC is the suite's root), runs its inner
# loop with SIZE, and prints `NAME SIZE: ok`. A wrong result prints what it got and ends with status 1.
# With ROUNDS the work is done that many times on one instance, each round timed by the monotonic clock
# (`Process.clock_gettime`, nanoseconds), and the times go to standard error when the last round is done.
#
# The fetched sources are loaded as they are. Nothing of the suite is copied into this file.

NAMES = %w[
  Bounce CD DeltaBlue Havlak Json List Mandelbrot
  NBody Permute Queens Richards Sieve Storage Towers
].freeze

def refuse(why)
  warn why
  warn 'usage: awfy.rb NAME SIZE [ROUNDS]'
  warn "  NAME is one of: #{NAMES.join(' ')}"
  exit 2
end

def count(text, what)
  refuse("#{what} is not a whole number above 0: #{text}") unless text.match?(/\A[0-9]+\z/) && text.to_i >= 1
  text.to_i
end

refuse('two or three words are needed') if ARGV.size < 2 || ARGV.size > 3
name = ARGV[0]
refuse("no program of the suite is named #{name}") unless NAMES.include?(name)
size = count(ARGV[1], 'SIZE')
timed = ARGV.size == 3
rounds = timed ? count(ARGV[2], 'ROUNDS') : 1
src = ENV['AWFY_SRC']
refuse('AWFY_SRC is not set: it names the folder the suite was fetched into') if src.nil? || src.empty?

# The suite's library has a class `Set` of its own. Since Ruby 4.0 `Set` is a core class, and a subclass of
# the core class is set up by `Set::SubclassCompatible`, so the suite's `IdentitySet < Set` would never run the
# suite's `Set#initialize` (Havlak then stops on a nil). The core name is taken away before the suite is
# loaded: its `class Set` then makes the class it means, and nothing of the core class is measured.
Object.send(:remove_const, :Set) if Object.const_defined?(:Set, false)

require File.join(src, 'benchmarks', 'Ruby', name.downcase)
bench = Object.const_get(name).new

# What a failed run got: the class is asked once more, outside every timed round. A class that has its own
# inner loop does not answer here; it has said what it got itself.
wrong = lambda do |error|
  got = '(its own loop does not give it back)'
  if error
    got = "(#{error.message})"
  else
    begin
      got = bench.benchmark.to_s
    rescue StandardError
      # kept as it is
    end
  end
  $stdout.write("#{name} #{size}: wrong result #{got}\n")
  $stdout.flush
  exit 1
end

times = []
rounds.times do
  failure = nil
  ok = false
  start = Process.clock_gettime(Process::CLOCK_MONOTONIC, :nanosecond)
  begin
    ok = bench.inner_benchmark_loop(size)
  rescue StandardError => e
    failure = e
  end
  times << (Process.clock_gettime(Process::CLOCK_MONOTONIC, :nanosecond) - start)
  wrong.call(failure) if failure
  wrong.call(nil) unless ok
end

$stdout.write("#{name} #{size}: ok\n")
$stdout.flush
$stderr.write(times.each_with_index.map { |t, i| "round #{i + 1} #{t}\n" }.join) if timed
