// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// The suite's own library: Vector, Set, IdentitySet, Dictionary, IdentityDictionary, Random, from Are We Fast Yet, in Go.
//
// Ported from benchmarks/Java/src/som/Vector.java, benchmarks/Java/src/som/Set.java,
// benchmarks/Java/src/som/IdentitySet.java, benchmarks/Java/src/som/Dictionary.java,
// benchmarks/Java/src/som/IdentityDictionary.java, benchmarks/Java/src/som/Random.java,
// benchmarks/Java/src/som/Constants.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Vector.java, Set.java, IdentitySet.java, Dictionary.java, Random.java, Constants.java:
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

package main

// The suite's own small library: Vector, Set, IdentitySet, Dictionary, IdentityDictionary and Random.
//
// Arrays are of a fixed size, as the suite asks: a slice is made once with its length and is never grown
// by Go's built-in `append`; a Vector that needs room makes a longer slice and copies.
//
// Go has one equality for a type, `==`, and for the pointers the suite keeps in its collections it is
// identity. So what the suite's IdentitySet and IdentityDictionary override (`equals` against `==`) is the
// same comparison here; the two types are kept so that the programs read as the suite's.

const initialSize = 10
const initialCapacity = 16

// Vector is the suite's growable array.
type Vector[E comparable] struct {
	storage  []E
	firstIdx int
	lastIdx  int
}

func vectorWith[E comparable](elem E) *Vector[E] {
	v := newVectorSized[E](1)
	v.append(elem)
	return v
}

func newVector[E comparable]() *Vector[E] {
	return &Vector[E]{}
}

func newVectorSized[E comparable](size int) *Vector[E] {
	v := &Vector[E]{}
	if size != 0 {
		v.storage = make([]E, size)
	}
	return v
}

func (v *Vector[E]) at(idx int) E {
	if v.storage == nil || idx >= len(v.storage) {
		var none E
		return none
	}
	return v.storage[idx]
}

func (v *Vector[E]) atPut(idx int, val E) {
	if v.storage == nil {
		v.storage = make([]E, max(idx+1, initialSize))
	} else if idx >= len(v.storage) {
		newLength := len(v.storage)
		for newLength <= idx {
			newLength *= 2
		}
		newStorage := make([]E, newLength)
		copy(newStorage, v.storage)
		v.storage = newStorage
	}
	v.storage[idx] = val
	if v.lastIdx < idx+1 {
		v.lastIdx = idx + 1
	}
}

func (v *Vector[E]) append(elem E) {
	if v.storage == nil {
		v.storage = make([]E, initialSize)
	} else if v.lastIdx >= len(v.storage) {
		newStorage := make([]E, 2*len(v.storage))
		copy(newStorage, v.storage)
		v.storage = newStorage
	}
	v.storage[v.lastIdx] = elem
	v.lastIdx++
}

func (v *Vector[E]) isEmpty() bool {
	return v.lastIdx == v.firstIdx
}

func (v *Vector[E]) forEach(fn func(E)) {
	for i := v.firstIdx; i < v.lastIdx; i++ {
		fn(v.storage[i])
	}
}

func (v *Vector[E]) hasSome(fn func(E) bool) bool {
	for i := v.firstIdx; i < v.lastIdx; i++ {
		if fn(v.storage[i]) {
			return true
		}
	}
	return false
}

func (v *Vector[E]) getOne(fn func(E) bool) E {
	for i := v.firstIdx; i < v.lastIdx; i++ {
		e := v.storage[i]
		if fn(e) {
			return e
		}
	}
	var none E
	return none
}

func (v *Vector[E]) first() E {
	if v.isEmpty() {
		var none E
		return none
	}
	return v.storage[v.firstIdx]
}

func (v *Vector[E]) removeFirst() E {
	if v.isEmpty() {
		var none E
		return none
	}
	v.firstIdx++
	return v.storage[v.firstIdx-1]
}

func (v *Vector[E]) remove(obj E) bool {
	if v.storage == nil || v.isEmpty() {
		return false
	}
	newArray := make([]E, v.capacity())
	newLast := 0
	found := false
	v.forEach(func(it E) {
		if it == obj {
			found = true
		} else {
			newArray[newLast] = it
			newLast++
		}
	})
	v.storage = newArray
	v.lastIdx = newLast
	v.firstIdx = 0
	return found
}

func (v *Vector[E]) removeAll() {
	v.firstIdx = 0
	v.lastIdx = 0
	if v.storage != nil {
		v.storage = make([]E, len(v.storage))
	}
}

func (v *Vector[E]) size() int {
	return v.lastIdx - v.firstIdx
}

func (v *Vector[E]) capacity() int {
	if v.storage == nil {
		return 0
	}
	return len(v.storage)
}

func (v *Vector[E]) sort(c func(a E, b E) int) {
	if v.size() > 0 {
		v.sortRange(v.firstIdx, v.lastIdx-1, c)
	}
}

func (v *Vector[E]) sortRange(i int, j int, c func(a E, b E) int) {
	if c == nil {
		v.defaultSort(i, j)
	}

	n := j + 1 - i
	if n <= 1 {
		return
	}

	di := v.storage[i]
	dj := v.storage[j]

	if c(di, dj) > 0 {
		swap(v.storage, i, j)
		di, dj = dj, di
	}

	if n > 2 {
		ij := (i + j) / 2
		dij := v.storage[ij]

		if c(di, dij) <= 0 {
			if c(dij, dj) > 0 {
				swap(v.storage, j, ij)
				dij = dj
			}
		} else {
			swap(v.storage, i, ij)
			dij = di
		}

		if n > 3 {
			k := i
			l := j - 1

			for {
				for k <= l && c(dij, v.storage[l]) <= 0 {
					l--
				}

				k++
				for k <= l && c(v.storage[k], dij) <= 0 {
					k++
				}

				if k > l {
					break
				}
				swap(v.storage, k, l)
			}

			v.sortRange(i, l, c)
			v.sortRange(k, j, c)
		}
	}
}

// The suite leaves these two unwritten in every language: no program reaches them.
func swap[E any](_ []E, _ int, _ int) {
	panic("not implemented")
}

func (v *Vector[E]) defaultSort(_ int, _ int) {
	panic("not implemented")
}

// Set is the suite's set: a Vector that is searched before it is added to.
type Set[E comparable] struct {
	items *Vector[E]
}

func newSet[E comparable]() *Set[E] {
	return newSetSized[E](initialSize)
}

func newSetSized[E comparable](size int) *Set[E] {
	return &Set[E]{items: newVectorSized[E](size)}
}

func (s *Set[E]) size() int {
	return s.items.size()
}

func (s *Set[E]) forEach(fn func(E)) {
	s.items.forEach(fn)
}

func (s *Set[E]) hasSome(fn func(E) bool) bool {
	return s.items.hasSome(fn)
}

func (s *Set[E]) getOne(fn func(E) bool) E {
	return s.items.getOne(fn)
}

func (s *Set[E]) add(obj E) {
	if !s.contains(obj) {
		s.items.append(obj)
	}
}

// A method cannot have a type of its own in Go, so the suite's `Set.collect` is a function.
func collect[E comparable, T comparable](s *Set[E], fn func(E) T) *Vector[T] {
	coll := newVector[T]()
	s.forEach(func(e E) {
		coll.append(fn(e))
	})
	return coll
}

func (s *Set[E]) contains(obj E) bool {
	return s.hasSome(func(e E) bool {
		return e == obj
	})
}

func (s *Set[E]) removeAll() {
	s.items.removeAll()
}

// IdentitySet is the suite's set by identity. `add` is written again because a method of the embedded Set
// would call Set's `contains`, not this one.
type IdentitySet[E comparable] struct {
	Set[E]
}

func newIdentitySet[E comparable]() *IdentitySet[E] {
	return newIdentitySetSized[E](initialSize)
}

func newIdentitySetSized[E comparable](size int) *IdentitySet[E] {
	return &IdentitySet[E]{Set: Set[E]{items: newVectorSized[E](size)}}
}

func (s *IdentitySet[E]) add(obj E) {
	if !s.contains(obj) {
		s.items.append(obj)
	}
}

func (s *IdentitySet[E]) contains(obj E) bool {
	return s.hasSome(func(e E) bool {
		return e == obj
	})
}

// CustomHash is what a key of a Dictionary answers.
type CustomHash interface {
	customHash() int
}

// DictionaryKey is a key that can be compared and hashed.
type DictionaryKey interface {
	comparable
	CustomHash
}

type dictionaryEntry[K DictionaryKey, V comparable] struct {
	hash  int
	key   K
	value V
	next  *dictionaryEntry[K, V]
}

func (e *dictionaryEntry[K, V]) match(hash int, key K) bool {
	return e.hash == hash && key == e.key
}

// Dictionary is the suite's hash table with chained buckets.
type Dictionary[K DictionaryKey, V comparable] struct {
	buckets    []*dictionaryEntry[K, V]
	numEntries int
}

func newDictionary[K DictionaryKey, V comparable]() *Dictionary[K, V] {
	return newDictionarySized[K, V](initialCapacity)
}

func newDictionarySized[K DictionaryKey, V comparable](size int) *Dictionary[K, V] {
	return &Dictionary[K, V]{buckets: make([]*dictionaryEntry[K, V], size)}
}

// The suite's hash is of 32 bits, with an unsigned shift.
func dictionaryHash[K DictionaryKey](key K) int {
	var none K
	if key == none {
		return 0
	}
	hash := int32(key.customHash())
	return int(hash ^ int32(uint32(hash)>>16))
}

func (d *Dictionary[K, V]) size() int {
	return d.numEntries
}

func (d *Dictionary[K, V]) isEmpty() bool {
	return d.numEntries == 0
}

func (d *Dictionary[K, V]) getBucketIdx(hash int) int {
	return (len(d.buckets) - 1) & hash
}

func (d *Dictionary[K, V]) getBucket(hash int) *dictionaryEntry[K, V] {
	return d.buckets[d.getBucketIdx(hash)]
}

func (d *Dictionary[K, V]) at(key K) V {
	hash := dictionaryHash(key)
	e := d.getBucket(hash)

	for e != nil {
		if e.match(hash, key) {
			return e.value
		}
		e = e.next
	}
	var none V
	return none
}

func (d *Dictionary[K, V]) containsKey(key K) bool {
	hash := dictionaryHash(key)
	e := d.getBucket(hash)

	for e != nil {
		if e.match(hash, key) {
			return true
		}
		e = e.next
	}
	return false
}

func (d *Dictionary[K, V]) atPut(key K, value V) {
	hash := dictionaryHash(key)
	i := d.getBucketIdx(hash)

	current := d.buckets[i]

	if current == nil {
		d.buckets[i] = d.newEntry(key, value, hash)
		d.numEntries++
	} else {
		d.insertBucketEntry(key, value, hash, current)
	}

	if d.numEntries > len(d.buckets) {
		d.resize()
	}
}

func (d *Dictionary[K, V]) newEntry(key K, value V, hash int) *dictionaryEntry[K, V] {
	return &dictionaryEntry[K, V]{hash: hash, key: key, value: value}
}

func (d *Dictionary[K, V]) insertBucketEntry(key K, value V, hash int, head *dictionaryEntry[K, V]) {
	current := head

	for {
		if current.match(hash, key) {
			current.value = value
			return
		}
		if current.next == nil {
			d.numEntries++
			current.next = d.newEntry(key, value, hash)
			return
		}
		current = current.next
	}
}

func (d *Dictionary[K, V]) resize() {
	oldStorage := d.buckets
	d.buckets = make([]*dictionaryEntry[K, V], len(oldStorage)*2)
	d.transferEntries(oldStorage)
}

func (d *Dictionary[K, V]) transferEntries(oldStorage []*dictionaryEntry[K, V]) {
	for i := 0; i < len(oldStorage); i++ {
		current := oldStorage[i]
		if current != nil {
			oldStorage[i] = nil

			if current.next == nil {
				d.buckets[current.hash&(len(d.buckets)-1)] = current
			} else {
				d.splitBucket(oldStorage, i, current)
			}
		}
	}
}

func (d *Dictionary[K, V]) splitBucket(oldStorage []*dictionaryEntry[K, V], i int, head *dictionaryEntry[K, V]) {
	var loHead, loTail, hiHead, hiTail *dictionaryEntry[K, V]
	current := head

	for current != nil {
		if (current.hash & len(oldStorage)) == 0 {
			if loTail == nil {
				loHead = current
			} else {
				loTail.next = current
			}
			loTail = current
		} else {
			if hiTail == nil {
				hiHead = current
			} else {
				hiTail.next = current
			}
			hiTail = current
		}
		current = current.next
	}

	if loTail != nil {
		loTail.next = nil
		d.buckets[i] = loHead
	}
	if hiTail != nil {
		hiTail.next = nil
		d.buckets[i+len(oldStorage)] = hiHead
	}
}

func (d *Dictionary[K, V]) removeAll() {
	d.buckets = make([]*dictionaryEntry[K, V], len(d.buckets))
	d.numEntries = 0
}

func (d *Dictionary[K, V]) getKeys() *Vector[K] {
	keys := newVectorSized[K](d.numEntries)
	for i := 0; i < len(d.buckets); i++ {
		current := d.buckets[i]
		for current != nil {
			keys.append(current.key)
			current = current.next
		}
	}
	return keys
}

func (d *Dictionary[K, V]) getValues() *Vector[V] {
	values := newVectorSized[V](d.numEntries)
	for i := 0; i < len(d.buckets); i++ {
		current := d.buckets[i]
		for current != nil {
			values.append(current.value)
			current = current.next
		}
	}
	return values
}

// IdentityDictionary is the suite's dictionary by identity of its keys (see the head of this file).
type IdentityDictionary[K DictionaryKey, V comparable] struct {
	Dictionary[K, V]
}

func newIdentityDictionary[K DictionaryKey, V comparable]() *IdentityDictionary[K, V] {
	return newIdentityDictionarySized[K, V](initialCapacity)
}

func newIdentityDictionarySized[K DictionaryKey, V comparable](size int) *IdentityDictionary[K, V] {
	return &IdentityDictionary[K, V]{Dictionary: Dictionary[K, V]{buckets: make([]*dictionaryEntry[K, V], size)}}
}

// Random is the suite's generator: the same numbers in every language.
type Random struct {
	seed int
}

func newRandom() *Random {
	return &Random{seed: 74755}
}

func (r *Random) next() int {
	r.seed = ((r.seed * 1309) + 13849) & 65535
	return r.seed
}
