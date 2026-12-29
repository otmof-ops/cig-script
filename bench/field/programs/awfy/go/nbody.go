// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: BSD-3-Clause
//
// NBody, from Are We Fast Yet, in Go.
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

//go:build !only || only_nbody

package main

import (
	"fmt"
	"math"
)

// The three values are variables, not constants: Go works out constants exactly, and the suite's result is
// held to the last digit of what floating-point arithmetic gives.
var (
	nbodyPi     = 3.141592653589793
	solarMass   = 4 * nbodyPi * nbodyPi
	daysPerYear = 365.24
)

// Go may join a multiplication and an addition into one fused operation, where the processor has one, unless
// the product is converted explicitly (the language's own rule). Every product below that is added to or
// taken from something is therefore written `float64(a * b)`: the energy is then the same on every machine.

// Body is one body of the system.
type Body struct {
	x    float64
	y    float64
	z    float64
	vx   float64
	vy   float64
	vz   float64
	mass float64
}

func (b *Body) offsetMomentum(px float64, py float64, pz float64) {
	b.vx = -(px / solarMass)
	b.vy = -(py / solarMass)
	b.vz = -(pz / solarMass)
}

func newBody(x float64, y float64, z float64, vx float64, vy float64, vz float64, mass float64) *Body {
	return &Body{
		x:    x,
		y:    y,
		z:    z,
		vx:   vx * daysPerYear,
		vy:   vy * daysPerYear,
		vz:   vz * daysPerYear,
		mass: mass * solarMass,
	}
}

func jupiter() *Body {
	return newBody(
		4.84143144246472090e+00,
		-1.16032004402742839e+00,
		-1.03622044471123109e-01,
		1.66007664274403694e-03,
		7.69901118419740425e-03,
		-6.90460016972063023e-05,
		9.54791938424326609e-04)
}

func saturn() *Body {
	return newBody(
		8.34336671824457987e+00,
		4.12479856412430479e+00,
		-4.03523417114321381e-01,
		-2.76742510726862411e-03,
		4.99852801234917238e-03,
		2.30417297573763929e-05,
		2.85885980666130812e-04)
}

func uranus() *Body {
	return newBody(
		1.28943695621391310e+01,
		-1.51111514016986312e+01,
		-2.23307578892655734e-01,
		2.96460137564761618e-03,
		2.37847173959480950e-03,
		-2.96589568540237556e-05,
		4.36624404335156298e-05)
}

func neptune() *Body {
	return newBody(
		1.53796971148509165e+01,
		-2.59193146099879641e+01,
		1.79258772950371181e-01,
		2.68067772490389322e-03,
		1.62824170038242295e-03,
		-9.51592254519715870e-05,
		5.15138902046611451e-05)
}

func sun() *Body {
	return newBody(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0)
}

// NBodySystem is the sun and the four outer planets.
type NBodySystem struct {
	bodies []*Body
}

func newNBodySystem() *NBodySystem {
	return &NBodySystem{bodies: createBodies()}
}

func createBodies() []*Body {
	bodies := []*Body{sun(), jupiter(), saturn(), uranus(), neptune()}

	px := 0.0
	py := 0.0
	pz := 0.0

	for _, b := range bodies {
		px += float64(b.vx * b.mass)
		py += float64(b.vy * b.mass)
		pz += float64(b.vz * b.mass)
	}

	bodies[0].offsetMomentum(px, py, pz)

	return bodies
}

func (s *NBodySystem) advance(dt float64) {
	for i := 0; i < len(s.bodies); i++ {
		iBody := s.bodies[i]

		for j := i + 1; j < len(s.bodies); j++ {
			jBody := s.bodies[j]
			dx := iBody.x - jBody.x
			dy := iBody.y - jBody.y
			dz := iBody.z - jBody.z

			dSquared := float64(dx*dx) + float64(dy*dy) + float64(dz*dz)
			distance := math.Sqrt(dSquared)
			mag := dt / float64(dSquared*distance)

			iBody.vx = iBody.vx - float64(dx*jBody.mass*mag)
			iBody.vy = iBody.vy - float64(dy*jBody.mass*mag)
			iBody.vz = iBody.vz - float64(dz*jBody.mass*mag)

			jBody.vx = jBody.vx + float64(dx*iBody.mass*mag)
			jBody.vy = jBody.vy + float64(dy*iBody.mass*mag)
			jBody.vz = jBody.vz + float64(dz*iBody.mass*mag)
		}
	}

	for _, body := range s.bodies {
		body.x = body.x + float64(dt*body.vx)
		body.y = body.y + float64(dt*body.vy)
		body.z = body.z + float64(dt*body.vz)
	}
}

func (s *NBodySystem) energy() float64 {
	e := 0.0

	for i := 0; i < len(s.bodies); i++ {
		iBody := s.bodies[i]
		e += float64(0.5 * iBody.mass *
			(float64(iBody.vx*iBody.vx) + float64(iBody.vy*iBody.vy) + float64(iBody.vz*iBody.vz)))

		for j := i + 1; j < len(s.bodies); j++ {
			jBody := s.bodies[j]
			dx := iBody.x - jBody.x
			dy := iBody.y - jBody.y
			dz := iBody.z - jBody.z

			distance := math.Sqrt(float64(dx*dx) + float64(dy*dy) + float64(dz*dz))
			e -= float64(iBody.mass*jBody.mass) / distance
		}
	}
	return e
}

// NBody moves the system for as many steps as the size says and checks its energy.
type NBody struct{}

func (n *NBody) innerBenchmarkLoop(innerIterations int) bool {
	system := newNBodySystem()
	for i := 0; i < innerIterations; i++ {
		system.advance(0.01)
	}

	return n.verify(system.energy(), innerIterations)
}

func (n *NBody) verify(result float64, innerIterations int) bool {
	if innerIterations == 1 {
		return result == -0.16907495402506745
	}
	if innerIterations == 1000 {
		return result == -0.169087605234606
	}
	if innerIterations == 2500 {
		return result == -0.16904494640912998
	}
	if innerIterations == 6000 {
		return result == -0.16906451438666262
	}
	if innerIterations == 15000 {
		return result == -0.169057006678299
	}
	if innerIterations == 40000 {
		return result == -0.16905240492390325
	}
	if innerIterations == 100000 {
		return result == -0.16907985939165887
	}
	if innerIterations == 250000 {
		return result == -0.1690859889909308
	}
	if innerIterations == 600000 {
		return result == -0.16909732952327347
	}
	if innerIterations == 1500000 {
		return result == -0.1690571525383204
	}
	if innerIterations == 4000000 {
		return result == -0.1690492626284344
	}
	if innerIterations == 10000000 {
		return result == -0.1690778416543499
	}
	if innerIterations == 16000000 {
		return result == -0.1690175726653723
	}

	fmt.Printf("No verification result for %d found\n", innerIterations)
	fmt.Printf("Result is: %v\n", result)
	return false
}

func (n *NBody) benchmark() any {
	panic("Should never be reached")
}

func (n *NBody) verifyResult(_ any) bool {
	panic("Should never be reached")
}

func init() {
	programs["NBody"] = func() Benchmark { return &NBody{} }
}
