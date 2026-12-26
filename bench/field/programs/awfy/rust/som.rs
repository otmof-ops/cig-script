// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// The suite's own library: Vector, Set, IdentitySet, Dictionary, IdentityDictionary, Random, from Are We Fast Yet, in Rust.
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

// The suite's own small library: Vector, Set, IdentitySet, Dictionary, IdentityDictionary and Random.
//
// An array is of a fixed size, as the suite asks: a boxed slice made once with its length; a Vector that
// needs room makes a longer one and moves its elements over. `Vec::push` is used nowhere in here.
//
// A closure is handed over as in the suite (`for_each`, `has_some`, `get_one`, `sort`); it is given a
// reference to the element. `at` gives a reference too: the caller clones what it keeps.
//
// The suite's `==` between two objects asks whether they are the same object. That is the trait `Same`:
// for an `Rc` the same allocation, for a number the same value.

use std::rc::Rc;

pub const INITIAL_SIZE: usize = 10;
pub const INITIAL_CAPACITY: usize = 16;

pub trait Same {
    fn same(&self, other: &Self) -> bool;
}

impl Same for i32 {
    fn same(&self, other: &Self) -> bool {
        self == other
    }
}

impl Same for usize {
    fn same(&self, other: &Self) -> bool {
        self == other
    }
}

impl<T: ?Sized> Same for Rc<T> {
    fn same(&self, other: &Self) -> bool {
        Rc::as_ptr(self) as *const () == Rc::as_ptr(other) as *const ()
    }
}

fn new_storage<E>(size: usize) -> Box<[Option<E>]> {
    (0..size).map(|_| None).collect()
}

fn grown<E>(old: Box<[Option<E>]>, new_length: usize) -> Box<[Option<E>]> {
    let mut storage = new_storage(new_length);
    for (i, slot) in old.into_vec().into_iter().enumerate() {
        storage[i] = slot;
    }
    storage
}

pub struct Vector<E> {
    storage: Option<Box<[Option<E>]>>,
    first_idx: usize,
    last_idx: usize,
}

impl<E> Vector<E> {
    pub fn new() -> Vector<E> {
        Vector {
            storage: None,
            first_idx: 0,
            last_idx: 0,
        }
    }

    pub fn with_size(size: usize) -> Vector<E> {
        Vector {
            storage: if size == 0 {
                None
            } else {
                Some(new_storage(size))
            },
            first_idx: 0,
            last_idx: 0,
        }
    }

    pub fn with(elem: E) -> Vector<E> {
        let mut v = Vector::with_size(1);
        v.append(elem);
        v
    }

    pub fn at(&self, idx: usize) -> Option<&E> {
        match &self.storage {
            Some(storage) if idx < storage.len() => storage[idx].as_ref(),
            _ => None,
        }
    }

    pub fn at_put(&mut self, idx: usize, val: E) {
        let storage = match self.storage.take() {
            None => new_storage(std::cmp::max(idx + 1, INITIAL_SIZE)),
            Some(storage) => {
                if idx >= storage.len() {
                    let mut new_length = storage.len();
                    while new_length <= idx {
                        new_length *= 2;
                    }
                    grown(storage, new_length)
                } else {
                    storage
                }
            }
        };
        let storage = self.storage.insert(storage);
        storage[idx] = Some(val);
        if self.last_idx < idx + 1 {
            self.last_idx = idx + 1;
        }
    }

    pub fn append(&mut self, elem: E) {
        let storage = match self.storage.take() {
            None => new_storage(INITIAL_SIZE),
            Some(storage) => {
                if self.last_idx >= storage.len() {
                    let doubled = 2 * storage.len();
                    grown(storage, doubled)
                } else {
                    storage
                }
            }
        };
        let storage = self.storage.insert(storage);
        storage[self.last_idx] = Some(elem);
        self.last_idx += 1;
    }

    pub fn is_empty(&self) -> bool {
        self.last_idx == self.first_idx
    }

    pub fn for_each<F: FnMut(&E)>(&self, mut f: F) {
        if let Some(storage) = &self.storage {
            for i in self.first_idx..self.last_idx {
                if let Some(e) = &storage[i] {
                    f(e);
                }
            }
        }
    }

    pub fn has_some<F: FnMut(&E) -> bool>(&self, mut f: F) -> bool {
        if let Some(storage) = &self.storage {
            for i in self.first_idx..self.last_idx {
                if let Some(e) = &storage[i] {
                    if f(e) {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub fn get_one<F: FnMut(&E) -> bool>(&self, mut f: F) -> Option<&E> {
        if let Some(storage) = &self.storage {
            for i in self.first_idx..self.last_idx {
                if let Some(e) = &storage[i] {
                    if f(e) {
                        return Some(e);
                    }
                }
            }
        }
        None
    }

    pub fn first(&self) -> Option<&E> {
        if self.is_empty() {
            return None;
        }
        Some(self.elem(self.first_idx))
    }

    // The element is moved out to the caller; its slot is not read again.
    pub fn remove_first(&mut self) -> Option<E> {
        if self.is_empty() {
            return None;
        }
        self.first_idx += 1;
        match &mut self.storage {
            Some(storage) => storage[self.first_idx - 1].take(),
            None => None,
        }
    }

    // The suite's `forEach` inside `remove`: one walk over the elements, which here moves each into the new
    // array or lets it go.
    fn move_each<F: FnMut(E)>(
        storage: Box<[Option<E>]>,
        first_idx: usize,
        last_idx: usize,
        mut f: F,
    ) {
        for (i, slot) in storage.into_vec().into_iter().enumerate() {
            if i >= first_idx && i < last_idx {
                if let Some(e) = slot {
                    f(e);
                }
            }
        }
    }

    pub fn remove_all(&mut self) {
        self.first_idx = 0;
        self.last_idx = 0;
        if let Some(storage) = &self.storage {
            self.storage = Some(new_storage(storage.len()));
        }
    }

    pub fn size(&self) -> usize {
        self.last_idx - self.first_idx
    }

    pub fn capacity(&self) -> usize {
        match &self.storage {
            Some(storage) => storage.len(),
            None => 0,
        }
    }

    pub fn sort<C: Fn(&E, &E) -> i32>(&mut self, c: C) {
        if self.size() > 0 {
            let (i, j) = (self.first_idx, self.last_idx - 1);
            self.sort_range(i, j, &c);
        }
    }

    // The element at a place that is known to hold one (the suite's sort reads its array directly).
    fn elem(&self, idx: usize) -> &E {
        match &self.storage {
            Some(storage) => storage[idx].as_ref().expect("an element"),
            None => panic!("an element"),
        }
    }

    fn sort_range<C: Fn(&E, &E) -> i32>(&mut self, i: usize, j: usize, c: &C) {
        let n = j + 1 - i;
        if n <= 1 {
            return;
        }

        // The suite keeps the elements it compares in variables (di, dj, dij). An element cannot be copied
        // here, so their places are kept instead; with no swap written they do not move.
        let (mut di, mut dj) = (i, j);

        if c(self.elem(di), self.elem(dj)) > 0 {
            self.swap(i, j);
            std::mem::swap(&mut di, &mut dj);
        }

        if n > 2 {
            let ij = (i + j) / 2;
            let mut dij = ij;

            if c(self.elem(di), self.elem(dij)) <= 0 {
                if c(self.elem(dij), self.elem(dj)) > 0 {
                    self.swap(j, ij);
                    dij = dj;
                }
            } else {
                self.swap(i, ij);
                dij = di;
            }

            if n > 3 {
                let mut k = i;
                let mut l = j - 1;

                loop {
                    while k <= l && c(self.elem(dij), self.elem(l)) <= 0 {
                        l -= 1;
                    }

                    k += 1;
                    while k <= l && c(self.elem(k), self.elem(dij)) <= 0 {
                        k += 1;
                    }

                    if k > l {
                        break;
                    }
                    self.swap(k, l);
                }

                self.sort_range(i, l, c);
                self.sort_range(k, j, c);
            }
        }
    }

    // The suite leaves this unwritten in every language: no program reaches it.
    fn swap(&mut self, _i: usize, _j: usize) {
        panic!("not implemented");
    }
}

impl<E: Same> Vector<E> {
    pub fn remove(&mut self, obj: &E) -> bool {
        if self.storage.is_none() || self.is_empty() {
            return false;
        }

        let mut new_array = new_storage(self.capacity());
        let mut new_last = 0;
        let mut found = false;

        let old = self.storage.take().expect("storage");
        Self::move_each(old, self.first_idx, self.last_idx, |it| {
            if it.same(obj) {
                found = true;
            } else {
                new_array[new_last] = Some(it);
                new_last += 1;
            }
        });

        self.storage = Some(new_array);
        self.last_idx = new_last;
        self.first_idx = 0;
        found
    }
}

/// The suite's Set: an element is in it when one that is equal is.
pub struct Set<E> {
    items: Vector<E>,
}

impl<E: PartialEq> Set<E> {
    pub fn new() -> Set<E> {
        Set::with_size(INITIAL_SIZE)
    }

    pub fn with_size(size: usize) -> Set<E> {
        Set {
            items: Vector::with_size(size),
        }
    }

    pub fn size(&self) -> usize {
        self.items.size()
    }

    pub fn for_each<F: FnMut(&E)>(&self, f: F) {
        self.items.for_each(f);
    }

    pub fn has_some<F: FnMut(&E) -> bool>(&self, f: F) -> bool {
        self.items.has_some(f)
    }

    pub fn get_one<F: FnMut(&E) -> bool>(&self, f: F) -> Option<&E> {
        self.items.get_one(f)
    }

    pub fn add(&mut self, obj: E) {
        if !self.contains(&obj) {
            self.items.append(obj);
        }
    }

    pub fn collect<T, F: FnMut(&E) -> T>(&self, mut f: F) -> Vector<T> {
        let mut coll = Vector::new();
        self.for_each(|e| coll.append(f(e)));
        coll
    }

    pub fn contains(&self, obj: &E) -> bool {
        self.has_some(|e| e == obj)
    }

    pub fn remove_all(&mut self) {
        self.items.remove_all();
    }
}

/// The suite's IdentitySet: an element is in it when that very object is.
pub struct IdentitySet<E> {
    items: Vector<E>,
}

impl<E: Same> IdentitySet<E> {
    pub fn new() -> IdentitySet<E> {
        IdentitySet::with_size(INITIAL_SIZE)
    }

    pub fn with_size(size: usize) -> IdentitySet<E> {
        IdentitySet {
            items: Vector::with_size(size),
        }
    }

    pub fn size(&self) -> usize {
        self.items.size()
    }

    pub fn for_each<F: FnMut(&E)>(&self, f: F) {
        self.items.for_each(f);
    }

    pub fn has_some<F: FnMut(&E) -> bool>(&self, f: F) -> bool {
        self.items.has_some(f)
    }

    pub fn get_one<F: FnMut(&E) -> bool>(&self, f: F) -> Option<&E> {
        self.items.get_one(f)
    }

    pub fn add(&mut self, obj: E) {
        if !self.contains(&obj) {
            self.items.append(obj);
        }
    }

    pub fn contains(&self, obj: &E) -> bool {
        self.has_some(|e| e.same(obj))
    }

    pub fn remove_all(&mut self) {
        self.items.remove_all();
    }
}

pub trait CustomHash {
    fn custom_hash(&self) -> i32;
}

impl<T: CustomHash> CustomHash for Rc<T> {
    fn custom_hash(&self) -> i32 {
        (**self).custom_hash()
    }
}

struct Entry<K, V> {
    hash: u32,
    key: K,
    value: V,
    next: Option<Box<Entry<K, V>>>,
}

impl<K: Same, V> Entry<K, V> {
    fn matches(&self, hash: u32, key: &K) -> bool {
        self.hash == hash && self.key.same(key)
    }
}

type Buckets<K, V> = Box<[Option<Box<Entry<K, V>>>]>;

/// The suite's IdentityDictionary: a hash table with chained buckets, a key found when it is that very
/// object. The suite's plain Dictionary differs from it only in asking `equals` of two keys; a key here is
/// an `Rc`, for which the suite's programs have no other equality, so the one type stands for both.
pub struct IdentityDictionary<K, V> {
    buckets: Buckets<K, V>,
    size: usize,
}

pub type Dictionary<K, V> = IdentityDictionary<K, V>;

impl<K: CustomHash + Same + Clone, V: Clone> IdentityDictionary<K, V> {
    pub fn new() -> IdentityDictionary<K, V> {
        IdentityDictionary::with_size(INITIAL_CAPACITY)
    }

    pub fn with_size(size: usize) -> IdentityDictionary<K, V> {
        IdentityDictionary {
            buckets: new_storage(size),
            size: 0,
        }
    }

    // The suite's hash is of 32 bits, with an unsigned shift.
    fn hash(key: &K) -> u32 {
        let hash = key.custom_hash() as u32;
        hash ^ (hash >> 16)
    }

    pub fn size(&self) -> usize {
        self.size
    }

    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    fn get_bucket_idx(&self, hash: u32) -> usize {
        (self.buckets.len() - 1) & (hash as usize)
    }

    fn get_bucket(&self, hash: u32) -> Option<&Entry<K, V>> {
        self.buckets[self.get_bucket_idx(hash)].as_deref()
    }

    pub fn at(&self, key: &K) -> Option<V> {
        let hash = Self::hash(key);
        let mut e = self.get_bucket(hash);

        while let Some(entry) = e {
            if entry.matches(hash, key) {
                return Some(entry.value.clone());
            }
            e = entry.next.as_deref();
        }
        None
    }

    pub fn contains_key(&self, key: &K) -> bool {
        let hash = Self::hash(key);
        let mut e = self.get_bucket(hash);

        while let Some(entry) = e {
            if entry.matches(hash, key) {
                return true;
            }
            e = entry.next.as_deref();
        }
        false
    }

    pub fn at_put(&mut self, key: K, value: V) {
        let hash = Self::hash(&key);
        let i = self.get_bucket_idx(hash);

        if self.buckets[i].is_none() {
            self.buckets[i] = Some(Self::new_entry(key, value, hash));
            self.size += 1;
        } else {
            self.insert_bucket_entry(key, value, hash, i);
        }

        if self.size > self.buckets.len() {
            self.resize();
        }
    }

    fn new_entry(key: K, value: V, hash: u32) -> Box<Entry<K, V>> {
        Box::new(Entry {
            hash,
            key,
            value,
            next: None,
        })
    }

    fn insert_bucket_entry(&mut self, key: K, value: V, hash: u32, bucket: usize) {
        let mut current = self.buckets[bucket]
            .as_mut()
            .expect("a bucket with an entry");

        loop {
            if current.matches(hash, &key) {
                current.value = value;
                return;
            }
            if current.next.is_none() {
                self.size += 1;
                current.next = Some(Self::new_entry(key, value, hash));
                return;
            }
            current = current.next.as_mut().expect("the next entry");
        }
    }

    fn resize(&mut self) {
        let new_storage = new_storage(self.buckets.len() * 2);
        let old_storage = std::mem::replace(&mut self.buckets, new_storage);
        self.transfer_entries(old_storage);
    }

    fn transfer_entries(&mut self, mut old_storage: Buckets<K, V>) {
        let old_length = old_storage.len();
        for i in 0..old_length {
            if let Some(current) = old_storage[i].take() {
                if current.next.is_none() {
                    let idx = (current.hash as usize) & (self.buckets.len() - 1);
                    self.buckets[idx] = Some(current);
                } else {
                    self.split_bucket(old_length, i, current);
                }
            }
        }
    }

    // The entries of one chain go to two chains, each in the order it had. A chain owns its entries, so
    // "the tail" is the place the next entry goes to.
    fn split_bucket(&mut self, old_length: usize, i: usize, head: Box<Entry<K, V>>) {
        let mut lo_head: Option<Box<Entry<K, V>>> = None;
        let mut hi_head: Option<Box<Entry<K, V>>> = None;
        {
            let mut lo_tail = &mut lo_head;
            let mut hi_tail = &mut hi_head;
            let mut current = Some(head);

            while let Some(mut entry) = current {
                current = entry.next.take();
                if (entry.hash as usize) & old_length == 0 {
                    lo_tail = &mut lo_tail.insert(entry).next;
                } else {
                    hi_tail = &mut hi_tail.insert(entry).next;
                }
            }
        }

        if lo_head.is_some() {
            self.buckets[i] = lo_head;
        }
        if hi_head.is_some() {
            self.buckets[i + old_length] = hi_head;
        }
    }

    pub fn remove_all(&mut self) {
        self.buckets = new_storage(self.buckets.len());
        self.size = 0;
    }

    pub fn get_keys(&self) -> Vector<K> {
        let mut keys = Vector::with_size(self.size);
        for i in 0..self.buckets.len() {
            let mut current = self.buckets[i].as_deref();
            while let Some(entry) = current {
                keys.append(entry.key.clone());
                current = entry.next.as_deref();
            }
        }
        keys
    }

    pub fn get_values(&self) -> Vector<V> {
        let mut values = Vector::with_size(self.size);
        for i in 0..self.buckets.len() {
            let mut current = self.buckets[i].as_deref();
            while let Some(entry) = current {
                values.append(entry.value.clone());
                current = entry.next.as_deref();
            }
        }
        values
    }
}

/// The suite's generator: the same numbers in every language.
pub struct Random {
    seed: i32,
}

impl Random {
    pub fn new() -> Random {
        Random { seed: 74755 }
    }

    pub fn next(&mut self) -> i32 {
        self.seed = ((self.seed * 1309) + 13849) & 65535;
        self.seed
    }
}
