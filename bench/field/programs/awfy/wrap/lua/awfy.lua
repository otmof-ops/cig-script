-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
-- SPDX-License-Identifier: FSL-1.1-ALv2
--
-- Are We Fast Yet, the suite's own Lua, as one process doing one job (Lua 5.4, Lua 5.5 and LuaJIT).
--
--   awfy.lua NAME SIZE [ROUNDS]
--
-- Loads the suite's object for NAME from the fetched sources (AWFY_SRC is the suite's root), runs its inner
-- loop with SIZE, and prints `NAME SIZE: ok`. A wrong result prints what it got and ends with status 1.
-- With ROUNDS the work is done that many times on the one object, each round timed, and the times go to
-- standard error when the last round is done.
--
-- The clock. Lua's own library has one clock finer than a second, `os.clock`: the processor time of the
-- process, which C gives in microseconds. It is what Lua 5.4 and 5.5 are timed by here (the suite's own
-- harness falls back to it too). LuaJIT has its `ffi` library, so there the system's monotonic clock is read,
-- in nanoseconds.
--
-- The fetched sources are loaded as they are. Nothing of the suite is copied into this file.

local NAMES = {
    'Bounce', 'CD', 'DeltaBlue', 'Havlak', 'Json', 'List', 'Mandelbrot',
    'NBody', 'Permute', 'Queens', 'Richards', 'Sieve', 'Storage', 'Towers',
}

local function refuse (why)
    io.stderr:write(why, '\nusage: awfy.lua NAME SIZE [ROUNDS]\n  NAME is one of: ',
                    table.concat(NAMES, ' '), '\n')
    os.exit(2)
end

local function count (text, what)
    if not text:match('^[0-9]+$') or tonumber(text) < 1 or #text > 15 then
        refuse(what .. ' is not a whole number above 0: ' .. text)
    end
    return tonumber(text)
end

if #arg < 2 or #arg > 3 then
    refuse('two or three words are needed')
end
local name = arg[1]
local known = false
for i = 1, #NAMES do
    known = known or NAMES[i] == name
end
if not known then
    refuse('no program of the suite is named ' .. name)
end
local size = count(arg[2], 'SIZE')
local timed = #arg == 3
local rounds = timed and count(arg[3], 'ROUNDS') or 1
local src = os.getenv('AWFY_SRC')
if not src or src == '' then
    refuse('AWFY_SRC is not set: it names the folder the suite was fetched into')
end

local now
local has_ffi, ffi = pcall(require, 'ffi')
if has_ffi then
    ffi.cdef [[
        typedef struct { long tv_sec; long tv_nsec; } awfy_timespec;
        int clock_gettime(int clock_id, awfy_timespec *tp);
    ]]
    local spec = ffi.new('awfy_timespec')
    local CLOCK_MONOTONIC = 1
    now = function ()
        ffi.C.clock_gettime(CLOCK_MONOTONIC, spec)
        return tonumber(spec.tv_sec) * 1e9 + tonumber(spec.tv_nsec)
    end
else
    local clock = os.clock
    now = function ()
        return clock() * 1e9
    end
end

package.path = src .. '/benchmarks/Lua/?.lua;' .. package.path
local bench = require(name:lower())

-- What a failed run got: the object is asked once more, outside every timed round. An object that has its
-- own inner loop does not answer here; it has said what it got itself.
local function wrong (problem)
    local got = '(its own loop does not give it back)'
    if problem ~= nil then
        got = '(' .. tostring(problem) .. ')'
    else
        local answered, answer = pcall(bench.benchmark, bench)
        if answered and answer ~= nil then
            got = tostring(answer)
        end
    end
    io.stdout:write(name, ' ', ('%d'):format(size), ': wrong result ', got, '\n')
    io.stdout:flush()
    os.exit(1)
end

local times = {}
for round = 1, rounds do
    local start = now()
    local finished, ok = pcall(bench.inner_benchmark_loop, bench, size)
    times[round] = now() - start
    if not finished then
        wrong(ok)
    end
    if not ok then
        wrong()
    end
end

io.stdout:write(name, ' ', ('%d'):format(size), ': ok\n')
io.stdout:flush()
if timed then
    for round = 1, rounds do
        io.stderr:write(('round %d %.0f\n'):format(round, times[round]))
    end
end
