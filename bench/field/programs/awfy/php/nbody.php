<?php

// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: BSD-3-Clause
//
// NBody, from Are We Fast Yet, in PHP.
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

declare(strict_types=1);

require_once __DIR__ . '/benchmark.php';

final class Body
{
    private const PI = 3.141592653589793;
    public const SOLAR_MASS = 4 * self::PI * self::PI;
    private const DAYS_PER_YEAR = 365.24;

    private float $x;
    private float $y;
    private float $z;
    private float $vx;
    private float $vy;
    private float $vz;
    private readonly float $mass;

    public function getX(): float
    {
        return $this->x;
    }

    public function getY(): float
    {
        return $this->y;
    }

    public function getZ(): float
    {
        return $this->z;
    }

    public function getVX(): float
    {
        return $this->vx;
    }

    public function getVY(): float
    {
        return $this->vy;
    }

    public function getVZ(): float
    {
        return $this->vz;
    }

    public function getMass(): float
    {
        return $this->mass;
    }

    public function setX(float $x): void
    {
        $this->x = $x;
    }

    public function setY(float $y): void
    {
        $this->y = $y;
    }

    public function setZ(float $z): void
    {
        $this->z = $z;
    }

    public function setVX(float $vx): void
    {
        $this->vx = $vx;
    }

    public function setVY(float $vy): void
    {
        $this->vy = $vy;
    }

    public function setVZ(float $vz): void
    {
        $this->vz = $vz;
    }

    public function offsetMomentum(float $px, float $py, float $pz): void
    {
        $this->vx = -($px / self::SOLAR_MASS);
        $this->vy = -($py / self::SOLAR_MASS);
        $this->vz = -($pz / self::SOLAR_MASS);
    }

    private function __construct(float $x, float $y, float $z, float $vx, float $vy, float $vz, float $mass)
    {
        $this->x = $x;
        $this->y = $y;
        $this->z = $z;
        $this->vx = $vx * self::DAYS_PER_YEAR;
        $this->vy = $vy * self::DAYS_PER_YEAR;
        $this->vz = $vz * self::DAYS_PER_YEAR;
        $this->mass = $mass * self::SOLAR_MASS;
    }

    public static function jupiter(): Body
    {
        return new Body(
            4.84143144246472090e+00,
            -1.16032004402742839e+00,
            -1.03622044471123109e-01,
            1.66007664274403694e-03,
            7.69901118419740425e-03,
            -6.90460016972063023e-05,
            9.54791938424326609e-04
        );
    }

    public static function saturn(): Body
    {
        return new Body(
            8.34336671824457987e+00,
            4.12479856412430479e+00,
            -4.03523417114321381e-01,
            -2.76742510726862411e-03,
            4.99852801234917238e-03,
            2.30417297573763929e-05,
            2.85885980666130812e-04
        );
    }

    public static function uranus(): Body
    {
        return new Body(
            1.28943695621391310e+01,
            -1.51111514016986312e+01,
            -2.23307578892655734e-01,
            2.96460137564761618e-03,
            2.37847173959480950e-03,
            -2.96589568540237556e-05,
            4.36624404335156298e-05
        );
    }

    public static function neptune(): Body
    {
        return new Body(
            1.53796971148509165e+01,
            -2.59193146099879641e+01,
            1.79258772950371181e-01,
            2.68067772490389322e-03,
            1.62824170038242295e-03,
            -9.51592254519715870e-05,
            5.15138902046611451e-05
        );
    }

    public static function sun(): Body
    {
        return new Body(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0);
    }
}

final class NBodySystem
{
    private readonly array $bodies;

    public function __construct()
    {
        $this->bodies = $this->createBodies();
    }

    private function createBodies(): array
    {
        $bodies = [Body::sun(), Body::jupiter(), Body::saturn(), Body::uranus(), Body::neptune()];

        $px = 0.0;
        $py = 0.0;
        $pz = 0.0;

        foreach ($bodies as $b) {
            $px += $b->getVX() * $b->getMass();
            $py += $b->getVY() * $b->getMass();
            $pz += $b->getVZ() * $b->getMass();
        }

        $bodies[0]->offsetMomentum($px, $py, $pz);

        return $bodies;
    }

    public function advance(float $dt): void
    {
        $length = count($this->bodies);
        for ($i = 0; $i < $length; ++$i) {
            $iBody = $this->bodies[$i];

            for ($j = $i + 1; $j < $length; ++$j) {
                $jBody = $this->bodies[$j];
                $dx = $iBody->getX() - $jBody->getX();
                $dy = $iBody->getY() - $jBody->getY();
                $dz = $iBody->getZ() - $jBody->getZ();

                $dSquared = $dx * $dx + $dy * $dy + $dz * $dz;
                $distance = sqrt($dSquared);
                $mag = $dt / ($dSquared * $distance);

                $iBody->setVX($iBody->getVX() - ($dx * $jBody->getMass() * $mag));
                $iBody->setVY($iBody->getVY() - ($dy * $jBody->getMass() * $mag));
                $iBody->setVZ($iBody->getVZ() - ($dz * $jBody->getMass() * $mag));

                $jBody->setVX($jBody->getVX() + ($dx * $iBody->getMass() * $mag));
                $jBody->setVY($jBody->getVY() + ($dy * $iBody->getMass() * $mag));
                $jBody->setVZ($jBody->getVZ() + ($dz * $iBody->getMass() * $mag));
            }
        }

        foreach ($this->bodies as $body) {
            $body->setX($body->getX() + $dt * $body->getVX());
            $body->setY($body->getY() + $dt * $body->getVY());
            $body->setZ($body->getZ() + $dt * $body->getVZ());
        }
    }

    public function energy(): float
    {
        $e = 0.0;
        $length = count($this->bodies);

        for ($i = 0; $i < $length; ++$i) {
            $iBody = $this->bodies[$i];
            $e += 0.5
                * $iBody->getMass()
                * ($iBody->getVX() * $iBody->getVX()
                    + $iBody->getVY() * $iBody->getVY()
                    + $iBody->getVZ() * $iBody->getVZ());

            for ($j = $i + 1; $j < $length; ++$j) {
                $jBody = $this->bodies[$j];
                $dx = $iBody->getX() - $jBody->getX();
                $dy = $iBody->getY() - $jBody->getY();
                $dz = $iBody->getZ() - $jBody->getZ();

                $distance = sqrt($dx * $dx + $dy * $dy + $dz * $dz);
                $e -= ($iBody->getMass() * $jBody->getMass()) / $distance;
            }
        }
        return $e;
    }
}

final class NBody extends Benchmark
{
    public function innerBenchmarkLoop(int $innerIterations): bool
    {
        $system = new NBodySystem();
        for ($i = 0; $i < $innerIterations; $i++) {
            $system->advance(0.01);
        }

        return $this->verify($system->energy(), $innerIterations);
    }

    private function verify(float $result, int $innerIterations): bool
    {
        if ($innerIterations === 1) {
            return $result === -0.16907495402506745;
        }
        if ($innerIterations === 1000) {
            return $result === -0.169087605234606;
        }
        if ($innerIterations === 2500) {
            return $result === -0.16904494640912998;
        }
        if ($innerIterations === 6000) {
            return $result === -0.16906451438666262;
        }
        if ($innerIterations === 15000) {
            return $result === -0.169057006678299;
        }
        if ($innerIterations === 40000) {
            return $result === -0.16905240492390325;
        }
        if ($innerIterations === 100000) {
            return $result === -0.16907985939165887;
        }
        if ($innerIterations === 250000) {
            return $result === -0.1690859889909308;
        }
        if ($innerIterations === 600000) {
            return $result === -0.16909732952327347;
        }
        if ($innerIterations === 1500000) {
            return $result === -0.1690571525383204;
        }
        if ($innerIterations === 4000000) {
            return $result === -0.1690492626284344;
        }
        if ($innerIterations === 10000000) {
            return $result === -0.1690778416543499;
        }
        if ($innerIterations === 16000000) {
            return $result === -0.1690175726653723;
        }

        echo 'No verification result for ' . $innerIterations . " found\n";
        echo 'Result is: ' . $result . "\n";
        return false;
    }

    public function benchmark(): mixed
    {
        throw new RuntimeException('Should never be reached');
    }

    public function verifyResult(mixed $result): bool
    {
        throw new RuntimeException('Should never be reached');
    }
}
