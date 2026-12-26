// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: BSD-3-Clause
//
// NBody, from Are We Fast Yet, in Zig.
//
// Ported from benchmarks/Java/src/NBody.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: the revised BSD license of the Computer Language
// Benchmarks Game, below. This file is changed from those sources: it is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In NBody.java:
//
// The Computer Language Benchmarks Game
// http://shootout.alioth.debian.org/
//
// Based on nbody.java and adapted based on the SOM version.
//
// The suite's LICENSE.md, under "Computer Language Benchmarks Game":
//
// Revised BSD license
//
// This is a specific instance of the Open Source Initiative (OSI) BSD license template
// http://www.opensource.org/licenses/bsd-license.php
//
//
// Copyright 2008-2012 Isaac Gouy
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without modification, are permitted provided that
// the following conditions are met:
//
//    Redistributions of source code must retain the above copyright notice, this list of conditions and the
//    following disclaimer.
//
//    Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the
//    following disclaimer in the documentation and/or other materials provided with the distribution.
//
//    Neither the name of "The Computer Language Benchmarks Game" nor the name of "The Computer Language
//    Shootout Benchmarks" nor the name "bencher" nor the names of its contributors may be used to endorse or
//    promote products derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED
// WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A
// PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO,
// PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE
// OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH
// DAMAGE.

const std = @import("std");

const pi: f64 = 3.141592653589793;
const solar_mass: f64 = 4.0 * pi * pi;
const days_per_year: f64 = 365.24;

const Body = struct {
    x: f64,
    y: f64,
    z: f64,
    vx: f64,
    vy: f64,
    vz: f64,
    mass: f64,

    fn offsetMomentum(self: *Body, px: f64, py: f64, pz: f64) void {
        self.vx = -(px / solar_mass);
        self.vy = -(py / solar_mass);
        self.vz = -(pz / solar_mass);
    }

    fn init(x: f64, y: f64, z: f64, vx: f64, vy: f64, vz: f64, mass: f64) Body {
        return .{
            .x = x,
            .y = y,
            .z = z,
            .vx = vx * days_per_year,
            .vy = vy * days_per_year,
            .vz = vz * days_per_year,
            .mass = mass * solar_mass,
        };
    }

    fn jupiter() Body {
        return init(
            4.84143144246472090e+00,
            -1.16032004402742839e+00,
            -1.03622044471123109e-01,
            1.66007664274403694e-03,
            7.69901118419740425e-03,
            -6.90460016972063023e-05,
            9.54791938424326609e-04,
        );
    }

    fn saturn() Body {
        return init(
            8.34336671824457987e+00,
            4.12479856412430479e+00,
            -4.03523417114321381e-01,
            -2.76742510726862411e-03,
            4.99852801234917238e-03,
            2.30417297573763929e-05,
            2.85885980666130812e-04,
        );
    }

    fn uranus() Body {
        return init(
            1.28943695621391310e+01,
            -1.51111514016986312e+01,
            -2.23307578892655734e-01,
            2.96460137564761618e-03,
            2.37847173959480950e-03,
            -2.96589568540237556e-05,
            4.36624404335156298e-05,
        );
    }

    fn neptune() Body {
        return init(
            1.53796971148509165e+01,
            -2.59193146099879641e+01,
            1.79258772950371181e-01,
            2.68067772490389322e-03,
            1.62824170038242295e-03,
            -9.51592254519715870e-05,
            5.15138902046611451e-05,
        );
    }

    fn sun() Body {
        return init(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0);
    }
};

const NBodySystem = struct {
    bodies: [5]Body,

    fn init() NBodySystem {
        return .{ .bodies = createBodies() };
    }

    fn createBodies() [5]Body {
        var bodies = [5]Body{ Body.sun(), Body.jupiter(), Body.saturn(), Body.uranus(), Body.neptune() };

        var px: f64 = 0.0;
        var py: f64 = 0.0;
        var pz: f64 = 0.0;

        for (bodies) |b| {
            px += b.vx * b.mass;
            py += b.vy * b.mass;
            pz += b.vz * b.mass;
        }

        bodies[0].offsetMomentum(px, py, pz);

        return bodies;
    }

    fn advance(self: *NBodySystem, dt: f64) void {
        var i: usize = 0;
        while (i < self.bodies.len) : (i += 1) {
            const i_body = &self.bodies[i];

            var j = i + 1;
            while (j < self.bodies.len) : (j += 1) {
                const j_body = &self.bodies[j];
                const dx = i_body.x - j_body.x;
                const dy = i_body.y - j_body.y;
                const dz = i_body.z - j_body.z;

                const d_squared = dx * dx + dy * dy + dz * dz;
                const distance = @sqrt(d_squared);
                const mag = dt / (d_squared * distance);

                i_body.vx = i_body.vx - (dx * j_body.mass * mag);
                i_body.vy = i_body.vy - (dy * j_body.mass * mag);
                i_body.vz = i_body.vz - (dz * j_body.mass * mag);

                j_body.vx = j_body.vx + (dx * i_body.mass * mag);
                j_body.vy = j_body.vy + (dy * i_body.mass * mag);
                j_body.vz = j_body.vz + (dz * i_body.mass * mag);
            }
        }

        for (&self.bodies) |*body| {
            body.x = body.x + dt * body.vx;
            body.y = body.y + dt * body.vy;
            body.z = body.z + dt * body.vz;
        }
    }

    fn energy(self: *const NBodySystem) f64 {
        var e: f64 = 0.0;

        var i: usize = 0;
        while (i < self.bodies.len) : (i += 1) {
            const i_body = &self.bodies[i];
            e += 0.5 * i_body.mass *
                (i_body.vx * i_body.vx + i_body.vy * i_body.vy + i_body.vz * i_body.vz);

            var j = i + 1;
            while (j < self.bodies.len) : (j += 1) {
                const j_body = &self.bodies[j];
                const dx = i_body.x - j_body.x;
                const dy = i_body.y - j_body.y;
                const dz = i_body.z - j_body.z;

                const distance = @sqrt(dx * dx + dy * dy + dz * dz);
                e -= (i_body.mass * j_body.mass) / distance;
            }
        }
        return e;
    }
};

pub const NBody = struct {
    pub fn innerBenchmarkLoop(self: *NBody, inner_iterations: i32) bool {
        var system = NBodySystem.init();
        var i: i32 = 0;
        while (i < inner_iterations) : (i += 1) {
            system.advance(0.01);
        }

        return self.verify(system.energy(), inner_iterations);
    }

    fn verify(self: *NBody, result: f64, inner_iterations: i32) bool {
        _ = self;
        return switch (inner_iterations) {
            1 => result == -0.16907495402506745,
            1000 => result == -0.169087605234606,
            2500 => result == -0.16904494640912998,
            6000 => result == -0.16906451438666262,
            15000 => result == -0.169057006678299,
            40000 => result == -0.16905240492390325,
            100000 => result == -0.16907985939165887,
            250000 => result == -0.1690859889909308,
            600000 => result == -0.16909732952327347,
            1500000 => result == -0.1690571525383204,
            4000000 => result == -0.1690492626284344,
            10000000 => result == -0.1690778416543499,
            16000000 => result == -0.1690175726653723,
            else => blk: {
                std.debug.print("No verification result for {d} found\nResult is: {d}\n", .{ inner_iterations, result });
                break :blk false;
            },
        };
    }
};
