# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: BSD-3-Clause
#
# NBody, from Are We Fast Yet, in Julia.
#
# Ported from benchmarks/Java/src/NBody.java of https://github.com/smarr/are-we-fast-yet at commit
# 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: the revised BSD license of the Computer Language
# Benchmarks Game, below. This file is changed from those sources: it is a port to another language.
#
# The notices of those sources follow as they stand there, each under the files that carry it.
#
# In NBody.java:
#
# The Computer Language Benchmarks Game
# http://shootout.alioth.debian.org/
#
# Based on nbody.java and adapted based on the SOM version.
#
# The suite's LICENSE.md, under "Computer Language Benchmarks Game":
#
# Revised BSD license
#
# This is a specific instance of the Open Source Initiative (OSI) BSD license template
# http://www.opensource.org/licenses/bsd-license.php
#
#
# Copyright 2008-2012 Isaac Gouy
# All rights reserved.
#
# Redistribution and use in source and binary forms, with or without modification, are permitted provided that
# the following conditions are met:
#
#    Redistributions of source code must retain the above copyright notice, this list of conditions and the
#    following disclaimer.
#
#    Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the
#    following disclaimer in the documentation and/or other materials provided with the distribution.
#
#    Neither the name of "The Computer Language Benchmarks Game" nor the name of "The Computer Language
#    Shootout Benchmarks" nor the name "bencher" nor the names of its contributors may be used to endorse or
#    promote products derived from this software without specific prior written permission.
#
# THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED
# WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A
# PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE FOR ANY
# DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO,
# PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
# CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE
# OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH
# DAMAGE.

const PI = 3.141592653589793
const SOLAR_MASS = 4 * PI * PI
const DAYS_PER_YEAR = 365.24

mutable struct Body
    x::Float64
    y::Float64
    z::Float64
    vx::Float64
    vy::Float64
    vz::Float64
    const mass::Float64
end

function offset_momentum!(body::Body, px::Float64, py::Float64, pz::Float64)
    body.vx = -(px / SOLAR_MASS)
    body.vy = -(py / SOLAR_MASS)
    body.vz = -(pz / SOLAR_MASS)
    return nothing
end

new_body(x::Float64, y::Float64, z::Float64, vx::Float64, vy::Float64, vz::Float64, mass::Float64) =
    Body(x, y, z, vx * DAYS_PER_YEAR, vy * DAYS_PER_YEAR, vz * DAYS_PER_YEAR, mass * SOLAR_MASS)

jupiter() = new_body(
    4.84143144246472090e+00,
    -1.16032004402742839e+00,
    -1.03622044471123109e-01,
    1.66007664274403694e-03,
    7.69901118419740425e-03,
    -6.90460016972063023e-05,
    9.54791938424326609e-04,
)

saturn() = new_body(
    8.34336671824457987e+00,
    4.12479856412430479e+00,
    -4.03523417114321381e-01,
    -2.76742510726862411e-03,
    4.99852801234917238e-03,
    2.30417297573763929e-05,
    2.85885980666130812e-04,
)

uranus() = new_body(
    1.28943695621391310e+01,
    -1.51111514016986312e+01,
    -2.23307578892655734e-01,
    2.96460137564761618e-03,
    2.37847173959480950e-03,
    -2.96589568540237556e-05,
    4.36624404335156298e-05,
)

neptune() = new_body(
    1.53796971148509165e+01,
    -2.59193146099879641e+01,
    1.79258772950371181e-01,
    2.68067772490389322e-03,
    1.62824170038242295e-03,
    -9.51592254519715870e-05,
    5.15138902046611451e-05,
)

sun() = new_body(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0)

struct NBodySystem
    bodies::Vector{Body}
end

NBodySystem() = NBodySystem(create_bodies())

function create_bodies()
    bodies = [sun(), jupiter(), saturn(), uranus(), neptune()]

    px = 0.0
    py = 0.0
    pz = 0.0

    for b in bodies
        px += b.vx * b.mass
        py += b.vy * b.mass
        pz += b.vz * b.mass
    end

    offset_momentum!(bodies[1], px, py, pz)

    return bodies
end

function advance!(system::NBodySystem, dt::Float64)
    bodies = system.bodies
    for i in 1:length(bodies)
        i_body = bodies[i]

        for j in (i + 1):length(bodies)
            j_body = bodies[j]
            dx = i_body.x - j_body.x
            dy = i_body.y - j_body.y
            dz = i_body.z - j_body.z

            d_squared = dx * dx + dy * dy + dz * dz
            distance = sqrt(d_squared)
            mag = dt / (d_squared * distance)

            i_body.vx = i_body.vx - (dx * j_body.mass * mag)
            i_body.vy = i_body.vy - (dy * j_body.mass * mag)
            i_body.vz = i_body.vz - (dz * j_body.mass * mag)

            j_body.vx = j_body.vx + (dx * i_body.mass * mag)
            j_body.vy = j_body.vy + (dy * i_body.mass * mag)
            j_body.vz = j_body.vz + (dz * i_body.mass * mag)
        end
    end

    for body in bodies
        body.x = body.x + dt * body.vx
        body.y = body.y + dt * body.vy
        body.z = body.z + dt * body.vz
    end
    return nothing
end

function energy(system::NBodySystem)
    bodies = system.bodies
    e = 0.0

    for i in 1:length(bodies)
        i_body = bodies[i]
        e += 0.5 * i_body.mass * (i_body.vx * i_body.vx + i_body.vy * i_body.vy + i_body.vz * i_body.vz)

        for j in (i + 1):length(bodies)
            j_body = bodies[j]
            dx = i_body.x - j_body.x
            dy = i_body.y - j_body.y
            dz = i_body.z - j_body.z

            distance = sqrt(dx * dx + dy * dy + dz * dz)
            e -= (i_body.mass * j_body.mass) / distance
        end
    end
    return e
end

struct NBody <: Benchmark end

function inner_benchmark_loop(bench::NBody, inner_iterations::Int)
    system = NBodySystem()
    for _ in 1:inner_iterations
        advance!(system, 0.01)
    end

    return verify(bench, energy(system), inner_iterations)
end

function verify(::NBody, result::Float64, inner_iterations::Int)
    if inner_iterations == 1
        return result == -0.16907495402506745
    end
    if inner_iterations == 1000
        return result == -0.169087605234606
    end
    if inner_iterations == 2500
        return result == -0.16904494640912998
    end
    if inner_iterations == 6000
        return result == -0.16906451438666262
    end
    if inner_iterations == 15000
        return result == -0.169057006678299
    end
    if inner_iterations == 40000
        return result == -0.16905240492390325
    end
    if inner_iterations == 100000
        return result == -0.16907985939165887
    end
    if inner_iterations == 250000
        return result == -0.1690859889909308
    end
    if inner_iterations == 600000
        return result == -0.16909732952327347
    end
    if inner_iterations == 1500000
        return result == -0.1690571525383204
    end
    if inner_iterations == 4000000
        return result == -0.1690492626284344
    end
    if inner_iterations == 10000000
        return result == -0.1690778416543499
    end
    if inner_iterations == 16000000
        return result == -0.1690175726653723
    end

    println("No verification result for ", inner_iterations, " found")
    println("Result is: ", result)
    return false
end

benchmark(::NBody) = error("Should never be reached")

verify_result(::NBody, result) = error("Should never be reached")
