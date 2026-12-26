// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Bounce, from Are We Fast Yet, in Zig.
//
// Ported from benchmarks/Java/src/Bounce.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Bounce.java:
//
// This code is based on the SOM class library.
//
// Copyright (c) 2001-2016 see AUTHORS.md file
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the 'Software'), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED 'AS IS', WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.

const Random = @import("som.zig").Random;
const Result = @import("benchmark.zig").Result;

const Ball = struct {
    x: i32,
    y: i32,
    x_vel: i32,
    y_vel: i32,

    fn init(random: *Random) Ball {
        const x = @mod(random.next(), 500);
        const y = @mod(random.next(), 500);
        const x_vel = @mod(random.next(), 300) - 150;
        const y_vel = @mod(random.next(), 300) - 150;
        return .{ .x = x, .y = y, .x_vel = x_vel, .y_vel = y_vel };
    }

    fn abs(value: i32) i32 {
        return if (value < 0) -value else value;
    }

    fn bounce(self: *Ball) bool {
        const x_limit: i32 = 500;
        const y_limit: i32 = 500;
        var bounced = false;

        self.x += self.x_vel;
        self.y += self.y_vel;
        if (self.x > x_limit) {
            self.x = x_limit;
            self.x_vel = -abs(self.x_vel);
            bounced = true;
        }
        if (self.x < 0) {
            self.x = 0;
            self.x_vel = abs(self.x_vel);
            bounced = true;
        }
        if (self.y > y_limit) {
            self.y = y_limit;
            self.y_vel = -abs(self.y_vel);
            bounced = true;
        }
        if (self.y < 0) {
            self.y = 0;
            self.y_vel = abs(self.y_vel);
            bounced = true;
        }
        return bounced;
    }
};

pub const Bounce = struct {
    pub fn benchmark(self: *Bounce) Result {
        _ = self;
        var random: Random = .{};

        const ball_count = 100;
        var bounces: i32 = 0;
        var balls: [ball_count]Ball = undefined;
        for (&balls) |*ball| ball.* = Ball.init(&random);

        var i: usize = 0;
        while (i < 50) : (i += 1) {
            for (&balls) |*ball| {
                if (ball.bounce()) bounces += 1;
            }
        }
        return .{ .int = bounces };
    }

    pub fn verifyResult(self: *Bounce, result: Result) bool {
        _ = self;
        return 1331 == result.int;
    }
};
