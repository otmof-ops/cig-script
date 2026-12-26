# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: MIT
#
# Bounce, from Are We Fast Yet, in Julia.
#
# Ported from benchmarks/Java/src/Bounce.java of https://github.com/smarr/are-we-fast-yet at commit
# 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
# is a port to another language.
#
# The notices of those sources follow as they stand there, each under the files that carry it.
#
# In Bounce.java:
#
# This code is based on the SOM class library.
#
# Copyright (c) 2001-2016 see AUTHORS.md file
#
# Permission is hereby granted, free of charge, to any person obtaining a copy
# of this software and associated documentation files (the 'Software'), to deal
# in the Software without restriction, including without limitation the rights
# to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
# copies of the Software, and to permit persons to whom the Software is
# furnished to do so, subject to the following conditions:
#
# The above copyright notice and this permission notice shall be included in
# all copies or substantial portions of the Software.
#
# THE SOFTWARE IS PROVIDED 'AS IS', WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
# IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
# FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
# AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
# LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
# OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
# THE SOFTWARE.

include("som.jl")

mutable struct Ball
    x::Int
    y::Int
    x_vel::Int
    y_vel::Int
end

function Ball(random::SomRandom)
    x = next!(random) % 500
    y = next!(random) % 500
    x_vel = (next!(random) % 300) - 150
    y_vel = (next!(random) % 300) - 150
    return Ball(x, y, x_vel, y_vel)
end

function bounce!(ball::Ball)
    x_limit = 500
    y_limit = 500
    bounced = false

    ball.x += ball.x_vel
    ball.y += ball.y_vel
    if ball.x > x_limit
        ball.x = x_limit
        ball.x_vel = -abs(ball.x_vel)
        bounced = true
    end
    if ball.x < 0
        ball.x = 0
        ball.x_vel = abs(ball.x_vel)
        bounced = true
    end
    if ball.y > y_limit
        ball.y = y_limit
        ball.y_vel = -abs(ball.y_vel)
        bounced = true
    end
    if ball.y < 0
        ball.y = 0
        ball.y_vel = abs(ball.y_vel)
        bounced = true
    end
    return bounced
end

struct Bounce <: Benchmark end

function benchmark(::Bounce)
    random = SomRandom()

    ball_count = 100
    bounces = 0
    balls = Vector{Ball}(undef, ball_count)
    for i in 1:ball_count
        balls[i] = Ball(random)
    end

    for _ in 1:50
        for ball in balls
            if bounce!(ball)
                bounces += 1
            end
        end
    end
    return bounces
end

verify_result(::Bounce, result) = 1331 == result
