// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
// launch: start one program for measure.py and say what it used.
//
//   launch [-c CPU] [-i FILE] [-o FILE] [-e FILE] [-E NAME=VALUE]... [-n COUNT] [-r REPORT] [-p] [-j FILE]
//          -- PROGRAM [ARGUMENT]...
//
// The program's environment is exactly the -E entries. Its standard input, output and error are the files
// given (/dev/null without one). For each of COUNT runs one line goes to REPORT, tab-separated:
//   wall_ns user_us system_us peak_kb minor_faults major_faults status
//   instructions cycles cache_misses branch_misses energy_before_uj energy_after_uj
// wall is the monotonic clock from just before the fork until the child is reaped; the next five are
// `wait4`'s. A value that could not be read is -1. Nothing is subtracted from anything.
//
// Why a launcher: a child's peak memory by `wait4` is at least what its parent held when it forked. Python
// holds tens of megabytes; this program is small, so the floor it leaves under every reading is small, the
// same for every side, and measured (measure.py's `floor`).
//
//   -c CPU   the program runs on this CPU only (set in the child, before the exec)
//   -p       hardware counters of the program and its children, user space only (perf_event_open). Where
//            the kernel refuses, the four columns are -1 and the program starts all the same
//   -j FILE  a counter of energy in microjoules (RAPL's energy_uj), read before the fork and after the wait
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/perf_event.h>
#include <sched.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/resource.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define COUNTERS 4
static const uint64_t counter_kind[COUNTERS] = {PERF_COUNT_HW_INSTRUCTIONS, PERF_COUNT_HW_CPU_CYCLES,
                                                PERF_COUNT_HW_CACHE_MISSES, PERF_COUNT_HW_BRANCH_MISSES};

static void die(const char *what) {
    fprintf(stderr, "launch: %s: %s\n", what, strerror(errno));
    exit(127);
}

static int64_t now_ns(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (int64_t)t.tv_sec * 1000000000 + t.tv_nsec;
}

static void pin(int cpu) {
    cpu_set_t set;
    CPU_ZERO(&set);
    CPU_SET(cpu, &set);
    if (sched_setaffinity(0, sizeof set, &set) != 0) die("sched_setaffinity");
}

static void redirect(const char *path, int fd, int flags) {
    int file = open(path ? path : "/dev/null", flags, 0644);
    if (file < 0) die(path ? path : "/dev/null");
    if (dup2(file, fd) < 0) die("dup2");
    if (file != fd) close(file);
}

/* One counter of `child` and of every process it starts, counting from its exec. -1 where refused. */
static int counter(pid_t child, uint64_t kind) {
    struct perf_event_attr attr;
    memset(&attr, 0, sizeof attr);
    attr.size = sizeof attr;
    attr.type = PERF_TYPE_HARDWARE;
    attr.config = kind;
    attr.disabled = 1;
    attr.enable_on_exec = 1;
    attr.inherit = 1;
    attr.exclude_kernel = 1;
    attr.exclude_hv = 1;
    return (int)syscall(SYS_perf_event_open, &attr, child, -1, -1, PERF_FLAG_FD_CLOEXEC);
}

static long long energy(const char *path) {
    long long value = -1;
    FILE *file = path ? fopen(path, "r") : NULL;
    if (!file) return -1;
    if (fscanf(file, "%lld", &value) != 1) value = -1;
    fclose(file);
    return value;
}

int main(int argc, char **argv) {
    int cpu = -1, count = 1, counters = 0;
    const char *in = NULL, *out = NULL, *err = NULL, *report = NULL, *joules = NULL;
    char *environment[512];
    int entries = 0;
    int opt;
    while ((opt = getopt(argc, argv, "+c:i:o:e:E:n:r:j:p")) != -1) {
        switch (opt) {
        case 'c': cpu = atoi(optarg); break;
        case 'i': in = optarg; break;
        case 'o': out = optarg; break;
        case 'e': err = optarg; break;
        case 'E':
            if (entries >= 511) {
                fprintf(stderr, "launch: too many -E\n");
                return 127;
            }
            environment[entries++] = optarg;
            break;
        case 'n': count = atoi(optarg); break;
        case 'r': report = optarg; break;
        case 'j': joules = optarg; break;
        case 'p': counters = 1; break;
        default: return 127;
        }
    }
    environment[entries] = NULL;
    if (optind >= argc) {
        fprintf(stderr, "launch: no program\n");
        return 127;
    }
    char **program = argv + optind;
    FILE *report_file = NULL;
    if (report) {
        report_file = fopen(report, "a");
        if (!report_file) die(report);
    }
    if (counters) { /* asked of this process first: where the kernel refuses, no child waits for a counter */
        int probe = counter(0, counter_kind[0]);
        if (probe < 0) counters = 0;
        else close(probe);
    }
    for (int run = 0; run < count; run++) {
        int gate[2] = {-1, -1};
        int fds[COUNTERS] = {-1, -1, -1, -1};
        if (counters && pipe2(gate, O_CLOEXEC) != 0) die("pipe");
        long long before = energy(joules);
        int64_t start = now_ns();
        pid_t child = fork();
        if (child < 0) die("fork");
        if (child == 0) {
            if (cpu >= 0) pin(cpu);
            redirect(in, 0, O_RDONLY);
            redirect(out, 1, O_WRONLY | O_CREAT | O_TRUNC);
            redirect(err, 2, O_WRONLY | O_CREAT | O_TRUNC);
            if (counters) { /* the counters are opened on this process by the parent: wait for them */
                char byte;
                close(gate[1]);
                if (read(gate[0], &byte, 1) < 0) _exit(127);
            }
            execve(program[0], program, environment);
            _exit(127);
        }
        if (counters) {
            for (int i = 0; i < COUNTERS; i++) fds[i] = counter(child, counter_kind[i]);
            close(gate[0]);
            close(gate[1]); /* the child reads the end of the pipe and goes on */
        }
        int status = 0;
        struct rusage used;
        if (wait4(child, &status, 0, &used) < 0) die("wait4");
        int64_t wall = now_ns() - start;
        long long after = energy(joules);
        long long counted[COUNTERS];
        for (int i = 0; i < COUNTERS; i++) {
            uint64_t value = 0;
            counted[i] = -1;
            if (fds[i] >= 0) {
                if (read(fds[i], &value, sizeof value) == sizeof value) counted[i] = (long long)value;
                close(fds[i]);
            }
        }
        if (report_file) {
            fprintf(report_file, "%lld\t%lld\t%lld\t%ld\t%ld\t%ld\t%d\t%lld\t%lld\t%lld\t%lld\t%lld\t%lld\n",
                    (long long)wall, (long long)used.ru_utime.tv_sec * 1000000 + used.ru_utime.tv_usec,
                    (long long)used.ru_stime.tv_sec * 1000000 + used.ru_stime.tv_usec, used.ru_maxrss,
                    used.ru_minflt, used.ru_majflt,
                    WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status), counted[0], counted[1],
                    counted[2], counted[3], before, after);
            fflush(report_file);
        }
    }
    return 0;
}
