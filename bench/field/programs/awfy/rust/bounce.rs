// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Bounce, from Are We Fast Yet, in Rust.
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

use crate::benchmark::{int_of, Benchmark, Outcome};
use crate::som::Random;

struct Ball {
    x: i32,
    y: i32,
    x_vel: i32,
    y_vel: i32,
}

impl Ball {
    fn new(random: &mut Random) -> Ball {
        let x = random.next() % 500;
        let y = random.next() % 500;
        let x_vel = (random.next() % 300) - 150;
        let y_vel = (random.next() % 300) - 150;
        Ball { x, y, x_vel, y_vel }
    }

    fn bounce(&mut self) -> bool {
        let x_limit = 500;
        let y_limit = 500;
        let mut bounced = false;

        self.x += self.x_vel;
        self.y += self.y_vel;
        if self.x > x_limit {
            self.x = x_limit;
            self.x_vel = -self.x_vel.abs();
            bounced = true;
        }
        if self.x < 0 {
            self.x = 0;
            self.x_vel = self.x_vel.abs();
            bounced = true;
        }
        if self.y > y_limit {
            self.y = y_limit;
            self.y_vel = -self.y_vel.abs();
            bounced = true;
        }
        if self.y < 0 {
            self.y = 0;
            self.y_vel = self.y_vel.abs();
            bounced = true;
        }
        bounced
    }
}

pub struct Bounce;

impl Bounce {
    pub fn new() -> Bounce {
        Bounce
    }
}

impl Benchmark for Bounce {
    fn benchmark(&mut self) -> Outcome {
        let mut random = Random::new();

        let ball_count = 100;
        let mut bounces = 0;
        let mut balls: Vec<Ball> = Vec::with_capacity(ball_count);
        for _ in 0..ball_count {
            balls.push(Ball::new(&mut random));
        }

        for _ in 0..50 {
            for ball in balls.iter_mut() {
                if ball.bounce() {
                    bounces += 1;
                }
            }
        }
        Box::new(bounces as i32)
    }

    fn verify_result(&mut self, result: Outcome) -> bool {
        1331 == int_of(&result)
    }
}
