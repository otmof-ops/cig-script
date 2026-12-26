# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: MIT
#
# The suite's own library: Vector, Set, IdentitySet, Dictionary, IdentityDictionary, Random, from Are We Fast Yet, in Julia.
#
# Ported from benchmarks/Java/src/som/Vector.java, benchmarks/Java/src/som/Set.java,
# benchmarks/Java/src/som/IdentitySet.java, benchmarks/Java/src/som/Dictionary.java,
# benchmarks/Java/src/som/IdentityDictionary.java, benchmarks/Java/src/som/Random.java,
# benchmarks/Java/src/som/Constants.java of https://github.com/smarr/are-we-fast-yet at commit
# 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
# is a port to another language.
#
# The notices of those sources follow as they stand there, each under the files that carry it.
#
# In Vector.java, Set.java, IdentitySet.java, Dictionary.java, Random.java, Constants.java:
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

# The suite's own small library: Vector, Set, IdentitySet, Dictionary, IdentityDictionary and Random.
#
# `Vector` and `Set` are names of Julia's own, so the suite's two are SomVector and SomSet here, and its
# Random is SomRandom. Places are counted from 1, as Julia counts (the suite's Lua does the same).
#
# A Julia array is used as an array of a fixed size, as the suite asks: it is made with its length and
# written by index inside that length; a SomVector that needs room makes a longer one and copies. Julia's
# own `push!` on an array is used nowhere.
#
# The function comes first where the suite hands a collection a closure (`for_each(v) do e ... end`).

const INITIAL_SIZE = 10
const INITIAL_CAPACITY = 16

struct NotImplemented <: Exception end

mutable struct SomVector{E}
    storage::Union{Nothing, Vector{Union{Nothing, E}}}
    first_idx::Int
    last_idx::Int
end

function new_storage(::Type{E}, size::Int) where {E}
    storage = Vector{Union{Nothing, E}}(undef, size)
    fill!(storage, nothing)
    return storage
end

SomVector{E}() where {E} = SomVector{E}(nothing, 1, 1)

SomVector{E}(size::Int) where {E} = SomVector{E}(size == 0 ? nothing : new_storage(E, size), 1, 1)

function vector_with(elem::E) where {E}
    v = SomVector{E}(1)
    append!(v, elem)
    return v
end

function grown(old::Vector{Union{Nothing, E}}, new_length::Int) where {E}
    storage = new_storage(E, new_length)
    copyto!(storage, 1, old, 1, length(old))
    return storage
end

function at(v::SomVector{E}, idx::Int) where {E}
    storage = v.storage
    if storage === nothing || idx > length(storage)
        return nothing
    end
    return storage[idx]
end

function at_put!(v::SomVector{E}, idx::Int, val::E) where {E}
    storage = v.storage
    if storage === nothing
        v.storage = new_storage(E, max(idx, INITIAL_SIZE))
    elseif idx > length(storage)
        new_length = length(storage)
        while new_length < idx
            new_length *= 2
        end
        v.storage = grown(storage, new_length)
    end
    v.storage[idx] = val
    if v.last_idx < idx + 1
        v.last_idx = idx + 1
    end
    return nothing
end

# `append!` is the suite's `append`: one element at the end.
function Base.append!(v::SomVector{E}, elem::E) where {E}
    storage = v.storage
    if storage === nothing
        v.storage = new_storage(E, INITIAL_SIZE)
    elseif v.last_idx > length(storage)
        v.storage = grown(storage, 2 * length(storage))
    end

    v.storage[v.last_idx] = elem
    v.last_idx += 1
    return nothing
end

Base.isempty(v::SomVector) = v.last_idx == v.first_idx

function for_each(fn, v::SomVector)
    i = v.first_idx
    while i < v.last_idx
        fn(v.storage[i])
        i += 1
    end
    return nothing
end

function has_some(fn, v::SomVector)
    i = v.first_idx
    while i < v.last_idx
        if fn(v.storage[i])
            return true
        end
        i += 1
    end
    return false
end

function get_one(fn, v::SomVector)
    i = v.first_idx
    while i < v.last_idx
        e = v.storage[i]
        if fn(e)
            return e
        end
        i += 1
    end
    return nothing
end

function Base.first(v::SomVector)
    if isempty(v)
        return nothing
    end
    return v.storage[v.first_idx]
end

function remove_first!(v::SomVector)
    if isempty(v)
        return nothing
    end
    v.first_idx += 1
    return v.storage[v.first_idx - 1]
end

function remove!(v::SomVector{E}, obj) where {E}
    if v.storage === nothing || isempty(v)
        return false
    end

    new_array = new_storage(E, capacity(v))
    new_last = 1
    found = false

    for_each(v) do it
        if it === obj
            found = true
        else
            new_array[new_last] = it
            new_last += 1
        end
    end

    v.storage = new_array
    v.last_idx = new_last
    v.first_idx = 1
    return found
end

function remove_all!(v::SomVector{E}) where {E}
    v.first_idx = 1
    v.last_idx = 1
    storage = v.storage
    if storage !== nothing
        v.storage = new_storage(E, length(storage))
    end
    return nothing
end

Base.length(v::SomVector) = v.last_idx - v.first_idx

capacity(v::SomVector) = v.storage === nothing ? 0 : length(v.storage)

function Base.sort!(v::SomVector, c)
    if length(v) > 0
        sort_range!(v, v.first_idx, v.last_idx - 1, c)
    end
    return nothing
end

function sort_range!(v::SomVector, i::Int, j::Int, c)
    if c === nothing
        default_sort!(v, i, j)
    end

    n = j + 1 - i
    if n <= 1
        return nothing
    end

    storage = v.storage
    di = storage[i]
    dj = storage[j]

    if c(di, dj) > 0
        swap!(storage, i, j)
        tt = di
        di = dj
        dj = tt
    end

    if n > 2
        ij = (i + j) ÷ 2
        dij = storage[ij]

        if c(di, dij) <= 0
            if c(dij, dj) > 0
                swap!(storage, j, ij)
                dij = dj
            end
        else
            swap!(storage, i, ij)
            dij = di
        end

        if n > 3
            k = i
            l = j - 1

            while true
                while k <= l && c(dij, storage[l]) <= 0
                    l -= 1
                end

                k += 1
                while k <= l && c(storage[k], dij) <= 0
                    k += 1
                end

                if k > l
                    break
                end
                swap!(storage, k, l)
            end

            sort_range!(v, i, l, c)
            sort_range!(v, k, j, c)
        end
    end
    return nothing
end

# The suite leaves these two unwritten in every language: no program reaches them.
swap!(storage, i::Int, j::Int) = throw(NotImplemented())

default_sort!(v::SomVector, i::Int, j::Int) = throw(NotImplemented())

# The suite's Set and its subclass IdentitySet: two types under one abstract type. What the subclass
# overrides, `contains`, is the method that differs.
abstract type AbstractSomSet{E} end

struct SomSet{E} <: AbstractSomSet{E}
    items::SomVector{E}
end

struct IdentitySet{E} <: AbstractSomSet{E}
    items::SomVector{E}
end

SomSet{E}() where {E} = SomSet{E}(SomVector{E}(INITIAL_SIZE))
SomSet{E}(size::Int) where {E} = SomSet{E}(SomVector{E}(size))
IdentitySet{E}() where {E} = IdentitySet{E}(SomVector{E}(INITIAL_SIZE))
IdentitySet{E}(size::Int) where {E} = IdentitySet{E}(SomVector{E}(size))

Base.length(s::AbstractSomSet) = length(s.items)

for_each(fn, s::AbstractSomSet) = for_each(fn, s.items)

has_some(fn, s::AbstractSomSet) = has_some(fn, s.items)

get_one(fn, s::AbstractSomSet) = get_one(fn, s.items)

function add!(s::AbstractSomSet{E}, obj::E) where {E}
    if !contains(s, obj)
        append!(s.items, obj)
    end
    return nothing
end

function collect_from(fn, s::AbstractSomSet, ::Type{T}) where {T}
    coll = SomVector{T}()
    for_each(s) do e
        append!(coll, fn(e))
    end
    return coll
end

contains(s::SomSet, obj) = has_some(e -> e == obj, s)

contains(s::IdentitySet, obj) = has_some(e -> e === obj, s)

remove_all!(s::AbstractSomSet) = remove_all!(s.items)

# The suite's Dictionary and its subclass IdentityDictionary, the same way. A key answers `custom_hash`.
function custom_hash end

mutable struct DictionaryEntry{K, V}
    const hash::Int
    const key::K
    value::V
    next::Union{Nothing, DictionaryEntry{K, V}}
end

abstract type AbstractSomDictionary{K, V} end

mutable struct SomDictionary{K, V} <: AbstractSomDictionary{K, V}
    buckets::Vector{Union{Nothing, DictionaryEntry{K, V}}}
    size::Int
end

mutable struct IdentityDictionary{K, V} <: AbstractSomDictionary{K, V}
    buckets::Vector{Union{Nothing, DictionaryEntry{K, V}}}
    size::Int
end

function new_buckets(::Type{K}, ::Type{V}, size::Int) where {K, V}
    buckets = Vector{Union{Nothing, DictionaryEntry{K, V}}}(undef, size)
    fill!(buckets, nothing)
    return buckets
end

SomDictionary{K, V}(size::Int = INITIAL_CAPACITY) where {K, V} = SomDictionary{K, V}(new_buckets(K, V, size), 0)

IdentityDictionary{K, V}(size::Int = INITIAL_CAPACITY) where {K, V} =
    IdentityDictionary{K, V}(new_buckets(K, V, size), 0)

match(::SomDictionary, e::DictionaryEntry, hash::Int, key) = e.hash == hash && key == e.key

match(::IdentityDictionary, e::DictionaryEntry, hash::Int, key) = e.hash == hash && e.key === key

# The suite's hash is of 32 bits, with an unsigned shift.
function hash_of(key)
    if key === nothing
        return 0
    end
    hash = custom_hash(key) & 0xFFFFFFFF
    return hash ⊻ (hash >>> 16)
end

Base.length(d::AbstractSomDictionary) = d.size

Base.isempty(d::AbstractSomDictionary) = d.size == 0

get_bucket_idx(d::AbstractSomDictionary, hash::Int) = ((length(d.buckets) - 1) & hash) + 1

get_bucket(d::AbstractSomDictionary, hash::Int) = d.buckets[get_bucket_idx(d, hash)]

function at(d::AbstractSomDictionary, key)
    hash = hash_of(key)
    e = get_bucket(d, hash)

    while e !== nothing
        if match(d, e, hash, key)
            return e.value
        end
        e = e.next
    end
    return nothing
end

function contains_key(d::AbstractSomDictionary, key)
    hash = hash_of(key)
    e = get_bucket(d, hash)

    while e !== nothing
        if match(d, e, hash, key)
            return true
        end
        e = e.next
    end
    return false
end

function at_put!(d::AbstractSomDictionary{K, V}, key::K, value::V) where {K, V}
    hash = hash_of(key)
    i = get_bucket_idx(d, hash)

    current = d.buckets[i]

    if current === nothing
        d.buckets[i] = new_entry(d, key, value, hash)
        d.size += 1
    else
        insert_bucket_entry!(d, key, value, hash, current)
    end

    if d.size > length(d.buckets)
        resize_buckets!(d)
    end
    return nothing
end

new_entry(::AbstractSomDictionary{K, V}, key::K, value::V, hash::Int) where {K, V} =
    DictionaryEntry{K, V}(hash, key, value, nothing)

function insert_bucket_entry!(d::AbstractSomDictionary, key, value, hash::Int, head::DictionaryEntry)
    current = head

    while true
        if match(d, current, hash, key)
            current.value = value
            return nothing
        end
        if current.next === nothing
            d.size += 1
            current.next = new_entry(d, key, value, hash)
            return nothing
        end
        current = current.next
    end
end

function resize_buckets!(d::AbstractSomDictionary{K, V}) where {K, V}
    old_storage = d.buckets
    d.buckets = new_buckets(K, V, length(old_storage) * 2)
    transfer_entries!(d, old_storage)
    return nothing
end

function transfer_entries!(d::AbstractSomDictionary, old_storage::Vector)
    for i in 1:length(old_storage)
        current = old_storage[i]
        if current !== nothing
            old_storage[i] = nothing

            if current.next === nothing
                d.buckets[(current.hash & (length(d.buckets) - 1)) + 1] = current
            else
                split_bucket!(d, old_storage, i, current)
            end
        end
    end
    return nothing
end

function split_bucket!(d::AbstractSomDictionary, old_storage::Vector, i::Int, head::DictionaryEntry)
    lo_head = nothing
    lo_tail = nothing
    hi_head = nothing
    hi_tail = nothing
    current = head

    while current !== nothing
        if (current.hash & length(old_storage)) == 0
            if lo_tail === nothing
                lo_head = current
            else
                lo_tail.next = current
            end
            lo_tail = current
        else
            if hi_tail === nothing
                hi_head = current
            else
                hi_tail.next = current
            end
            hi_tail = current
        end
        current = current.next
    end

    if lo_tail !== nothing
        lo_tail.next = nothing
        d.buckets[i] = lo_head
    end
    if hi_tail !== nothing
        hi_tail.next = nothing
        d.buckets[i + length(old_storage)] = hi_head
    end
    return nothing
end

function remove_all!(d::AbstractSomDictionary{K, V}) where {K, V}
    d.buckets = new_buckets(K, V, length(d.buckets))
    d.size = 0
    return nothing
end

function get_keys(d::AbstractSomDictionary{K, V}) where {K, V}
    keys = SomVector{K}(d.size)
    for i in 1:length(d.buckets)
        current = d.buckets[i]
        while current !== nothing
            append!(keys, current.key)
            current = current.next
        end
    end
    return keys
end

function get_values(d::AbstractSomDictionary{K, V}) where {K, V}
    values = SomVector{V}(d.size)
    for i in 1:length(d.buckets)
        current = d.buckets[i]
        while current !== nothing
            append!(values, current.value)
            current = current.next
        end
    end
    return values
end

# The suite's generator: the same numbers in every language.
mutable struct SomRandom
    seed::Int
end

SomRandom() = SomRandom(74755)

function next!(r::SomRandom)
    r.seed = ((r.seed * 1309) + 13849) & 65535
    return r.seed
end
