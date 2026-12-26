# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: BSD-3-Clause
#
# Mandelbrot, from Are We Fast Yet, in Julia.
#
# Ported from benchmarks/Java/src/Mandelbrot.java of https://github.com/smarr/are-we-fast-yet at commit
# 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: the revised BSD license below. This file is
# changed from those sources: it is a port to another language.
#
# The notices of those sources follow as they stand there, each under the files that carry it.
#
# In Mandelbrot.java:
#
# This benchmark has been modified based on the SOM benchmark.
#
# Copyright (C) 2004-2013 Brent Fulgham
#
# All rights reserved.
#
# Redistribution and use in source and binary forms, with or without
# modification, are permitted provided that the following conditions are met:
#
#   * Redistributions of source code must retain the above copyright notice,
#     this list of conditions and the following disclaimer.
#
#   * Redistributions in binary form must reproduce the above copyright notice,
#     this list of conditions and the following disclaimer in the documentation
#     and/or other materials provided with the distribution.
#
#   * Neither the name of "The Computer Language Benchmarks Game" nor the name
#     of "The Computer Language Shootout Benchmarks" nor the names of its
#     contributors may be used to endorse or promote products derived from this
#     software without specific prior written permission.
#
# THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
# AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
# IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
# DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE
# FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
# DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
# SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
# CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
# OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
# OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

struct Mandelbrot <: Benchmark end

inner_benchmark_loop(bench::Mandelbrot, inner_iterations::Int) =
    verify(bench, mandelbrot(bench, inner_iterations), inner_iterations)

benchmark(::Mandelbrot) = error("Should never be reached")

verify_result(::Mandelbrot, result) = error("Should never be reached")

function verify(::Mandelbrot, result::Int, inner_iterations::Int)
    if inner_iterations == 1
        return result == 128
    end
    if inner_iterations == 30
        return result == 13243
    end
    if inner_iterations == 50
        return result == 37233
    end
    if inner_iterations == 80
        return result == 84972
    end
    if inner_iterations == 130
        return result == 232154
    end
    if inner_iterations == 220
        return result == 639352
    end
    if inner_iterations == 370
        return result == 1785368
    end
    if inner_iterations == 500
        return result == 3233055
    end
    if inner_iterations == 600
        return result == 4605659
    end
    if inner_iterations == 750
        return result == 7201862
    end
    if inner_iterations == 1000
        return result == 12761391
    end
    if inner_iterations == 1700
        return result == 36933170
    end
    if inner_iterations == 2800
        return result == 99817673
    end

    println("No verification result for ", inner_iterations, " found")
    println("Result is: ", result)
    return false
end

function mandelbrot(::Mandelbrot, size::Int)
    sum = 0
    byte_acc = 0
    bit_num = 0

    y = 0

    while y < size
        ci = (2.0 * y / size) - 1.0
        x = 0

        while x < size
            zrzr = 0.0
            zi = 0.0
            zizi = 0.0
            cr = (2.0 * x / size) - 1.5

            z = 0
            not_done = true
            escape = 0
            while not_done && z < 50
                zr = zrzr - zizi + cr
                zi = 2.0 * zr * zi + ci

                # preserve recalculation
                zrzr = zr * zr
                zizi = zi * zi

                if zrzr + zizi > 4.0
                    not_done = false
                    escape = 1
                end
                z += 1
            end

            byte_acc = (byte_acc << 1) + escape
            bit_num += 1

            # Code is very similar for these cases, but using separate blocks
            # ensures we skip the shifting when it's unnecessary, which is most cases.
            if bit_num == 8
                sum += byte_acc
                byte_acc = 0
                bit_num = 0
            elseif x == size - 1
                byte_acc <<= (8 - bit_num)
                sum += byte_acc
                byte_acc = 0
                bit_num = 0
            end
            x += 1
        end
        y += 1
    end

    return sum
end
