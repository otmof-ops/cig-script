// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
// launch: start one program for measure.py and say what it used, with everything it started.
//
//   launch [-c CPUS] [-i FILE] [-o FILE] [-e FILE] [-E NAME=VALUE]... [-n COUNT] [-r REPORT] [-p] [-m]
//          [-t SECONDS] [-w SECONDS] [-j FILE] [-R] -- PROGRAM [ARGUMENT]...
//
// The program's environment is exactly the -E entries. Its standard input, output and error are the files
// given (/dev/null without one). For each of COUNT runs one line goes to REPORT, tab-separated:
//   wall_ns user_us system_us own_kb minor_faults major_faults status
//   instructions cycles cache_misses branch_misses energy_before_uj energy_after_uj
//   after_ns tree_kb processes ended
// wall is the monotonic clock from just before the fork until the program's end. A value that could not be read
// is -1. Nothing is subtracted from anything.
//
// What a program leaves running is waited for too: this process adopts every orphan of its run (a subreaper), so a
// compiler that goes on in the background is in its side's numbers and out of the next side's way. The processor
// time, the page faults and the counters are those of all processes together. after_ns is how long after the
// program's own end the last of them ended, 0 where nothing was left.
//
// own_kb is the largest resident set of any one process, from the kernel. tree_kb is the most that all of them held
// at one moment: a thread adds up their resident sets every millisecond (-m). A page that two of them share counts
// in both, and a peak shorter than a millisecond can be missed. A process counts from the second look at it, 4 ms
// after the first: until its exec, a new one shows its parent's memory as its own. processes is the most there were
// at a time. The kernel has to list a process's children (CONFIG_PROC_CHILDREN), else both are -1.
//
// Why a launcher: a child's peak memory by `wait4` is at least what its parent held when it forked. Python
// holds tens of megabytes; this program is small, so the floor it leaves under every reading is small, the
// same for every side, and measured (measure.py's `floor`).
//
//   -c CPUS     the program runs on these processors only, as in 0-5,8 (set in the child, before the exec)
//   -p          hardware counters of the program and its children, user space only (perf_event_open). Where
//               the kernel refuses, the four columns are -1 and the program starts all the same
//   -m          read the memory of all processes together
//   -t SECONDS  the program gets no longer: it and all it started are killed (ended = 1)
//   -w SECONDS  what it left running gets no longer after the program's end (ended = 2)
//   -j FILE     a counter of energy in microjoules (RAPL's energy_uj), read before the fork and after the last end
//   -R          standard output is a pipe. A thread of this process reads it as it comes, 64 KB at the most at a
//               time, and writes it to the file of -o. A program that waits for its reader does so in its own time
#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <linux/perf_event.h>
#include <pthread.h>
#include <sched.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/prctl.h>
#include <sys/resource.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define COUNTERS 4
#define MOST 4096  /* processes of one run that are looked at */
#define LOOK 4     /* the processes are looked up anew every so many readings of their memory */
#define NEVER INT64_MAX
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

static void rest_us(long us) {
    struct timespec t = {us / 1000000, us % 1000000 * 1000};
    nanosleep(&t, NULL);
}

/* "0-5,8" as a set; -1 where it is no such list. */
static int cpus(const char *at, cpu_set_t *set) {
    CPU_ZERO(set);
    for (;;) {
        char *end;
        long low = strtol(at, &end, 10), high = low;
        if (end == at) return -1;
        if (*end == '-') {
            at = end + 1;
            high = strtol(at, &end, 10);
            if (end == at) return -1;
        }
        if (low < 0 || high < low || high >= CPU_SETSIZE) return -1;
        for (long cpu = low; cpu <= high; cpu++) CPU_SET(cpu, set);
        if (*end == '\0') return 0;
        if (*end != ',') return -1;
        at = end + 1;
    }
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

/* ---- the processes of a run ---- */

static int holds(const pid_t *list, int n, pid_t pid) {
    for (int i = 0; i < n; i++)
        if (list[i] == pid) return 1;
    return 0;
}

/* `list` with the children of every thread of `pid` behind its n; the new n. */
static int children(pid_t pid, pid_t *list, int n) {
    char path[320], text[4096];
    snprintf(path, sizeof path, "/proc/%d/task", (int)pid);
    DIR *threads = opendir(path);
    if (!threads) return n;
    for (struct dirent *entry; (entry = readdir(threads));) {
        if (entry->d_name[0] == '.') continue;
        snprintf(path, sizeof path, "/proc/%d/task/%s/children", (int)pid, entry->d_name);
        int file = open(path, O_RDONLY | O_CLOEXEC);
        if (file < 0) continue;
        long number = 0;
        ssize_t got;
        while ((got = read(file, text, sizeof text)) > 0)
            for (ssize_t i = 0; i < got; i++) { /* "12 345 ": every number has its space */
                if (text[i] >= '0' && text[i] <= '9') number = number * 10 + (text[i] - '0');
                else if (number) {
                    if (n < MOST && !holds(list, n, (pid_t)number)) list[n++] = (pid_t)number;
                    number = 0;
                }
            }
        close(file);
    }
    closedir(threads);
    return n;
}

/* Everybody of this run: what this process started or adopted, and what those did. */
static int everybody(pid_t *list) {
    int n = children(getpid(), list, 0);
    for (int i = 0; i < n; i++) n = children(list[i], list, n);
    return n;
}

static long resident_kb(pid_t pid) {
    char path[64], text[128];
    snprintf(path, sizeof path, "/proc/%d/statm", (int)pid);
    int file = open(path, O_RDONLY | O_CLOEXEC);
    if (file < 0) return 0;
    ssize_t got = read(file, text, sizeof text - 1);
    close(file);
    if (got <= 0) return 0;
    text[got] = '\0';
    long pages = 0;
    if (sscanf(text, "%*s %ld", &pages) != 1) return 0;
    return pages * (sysconf(_SC_PAGESIZE) / 1024);
}

struct watch {
    _Atomic int state;   /* 0: nothing started yet, 1: something runs, 2: all is over */
    _Atomic int64_t due; /* whoever runs at this time is killed */
    _Atomic int late;    /* and somebody was */
    int memory;
    long peak_kb, most;
};

static void *watch(void *given) {
    static pid_t lists[2][MOST];
    struct watch *w = given;
    pid_t *here = lists[0], *before = lists[1];
    int n = 0, was = 0;
    while (atomic_load(&w->state) == 0) rest_us(20);
    for (unsigned turn = 0; atomic_load(&w->state) == 1; turn++) {
        if (w->memory && turn % LOOK == 0) {
            pid_t *swap = before;
            before = here, was = n;
            here = swap, n = everybody(here);
        }
        if (w->memory) {
            long sum = 0, alive = 0;
            for (int i = 0; i < n; i++) {
                long kb = holds(before, was, here[i]) ? resident_kb(here[i]) : 0;
                sum += kb;
                alive += kb > 0; /* one that has ended and is not waited for yet holds nothing */
            }
            if (sum > w->peak_kb) w->peak_kb = sum;
            if (alive > w->most) w->most = alive;
        }
        if (now_ns() > atomic_load(&w->due)) {
            atomic_store(&w->late, 1);
            n = everybody(here);
            for (int i = 0; i < n; i++) kill(here[i], SIGKILL);
        }
        rest_us(w->memory ? 1000 : 10000);
    }
    return NULL;
}

/* What comes out of a pipe goes into a file, until nobody can write into it any more. */
struct carried {
    int from, to;
};

static void *carry(void *given) {
    static char text[64 << 10];
    struct carried *c = given;
    for (ssize_t got; (got = read(c->from, text, sizeof text)) != 0;) {
        if (got < 0 && errno == EINTR) continue;
        if (got < 0) die("read");
        for (ssize_t gone = 0, now; gone < got; gone += now)
            if ((now = write(c->to, text + gone, (size_t)(got - gone))) < 0) die("write");
    }
    return NULL;
}

static void thread(pthread_t *made, void *(*does)(void *), void *given) {
    pthread_attr_t small; /* the launcher lies inside a run's memory limit, so its threads get no 8 MB of stack */
    if (pthread_attr_init(&small) != 0 || pthread_attr_setstacksize(&small, 256 << 10) != 0) die("pthread_attr");
    if (pthread_create(made, &small, does, given) != 0) die("pthread_create");
    pthread_attr_destroy(&small);
}

int main(int argc, char **argv) {
    int count = 1, counters = 0, pinned = 0, memory = 0, piped = 0;
    double most = 0, left = 0;
    cpu_set_t where;
    const char *in = NULL, *out = NULL, *err = NULL, *report = NULL, *joules = NULL;
    char *environment[512];
    int entries = 0;
    int opt;
    while ((opt = getopt(argc, argv, "+c:i:o:e:E:n:r:j:t:w:pmR")) != -1) {
        switch (opt) {
        case 'c':
            if (cpus(optarg, &where) != 0) {
                fprintf(stderr, "launch: no list of processors: %s\n", optarg);
                return 127;
            }
            pinned = 1;
            break;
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
        case 't': most = atof(optarg); break;
        case 'w': left = atof(optarg); break;
        case 'p': counters = 1; break;
        case 'm': memory = 1; break;
        case 'R': piped = 1; break;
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
    if (prctl(PR_SET_CHILD_SUBREAPER, 1) != 0) die("prctl");
    if (counters) { /* asked of this process first: where the kernel refuses, no child waits for a counter */
        int probe = counter(0, counter_kind[0]);
        if (probe < 0) counters = 0;
        else close(probe);
    }
    if (memory) {
        char path[64];
        snprintf(path, sizeof path, "/proc/self/task/%d/children", (int)getpid());
        memory = access(path, R_OK) == 0;
    }
    for (int run = 0; run < count; run++) {
        int gate[2] = {-1, -1};
        int fds[COUNTERS] = {-1, -1, -1, -1};
        if (counters && pipe2(gate, O_CLOEXEC) != 0) die("pipe");
        struct watch w = {.state = 0, .due = NEVER, .late = 0, .memory = memory};
        pthread_t watcher, reader;
        thread(&watcher, watch, &w);
        int through[2] = {-1, -1};
        struct carried output = {-1, -1};
        if (piped) {
            if (pipe2(through, O_CLOEXEC) != 0) die("pipe");
            output.from = through[0];
            output.to = open(out ? out : "/dev/null", O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0644);
            if (output.to < 0) die(out ? out : "/dev/null");
            thread(&reader, carry, &output);
        }
        long long before = energy(joules);
        int64_t start = now_ns();
        pid_t child = fork();
        if (child < 0) die("fork");
        if (child == 0) {
            if (pinned && sched_setaffinity(0, sizeof where, &where) != 0) die("sched_setaffinity");
            redirect(in, 0, O_RDONLY);
            if (!piped) redirect(out, 1, O_WRONLY | O_CREAT | O_TRUNC);
            else if (dup2(through[1], 1) < 0) die("dup2");
            redirect(err, 2, O_WRONLY | O_CREAT | O_TRUNC);
            if (counters) { /* the counters are opened on this process by the parent: wait for them */
                char byte;
                close(gate[1]);
                if (read(gate[0], &byte, 1) < 0) _exit(127);
            }
            execve(program[0], program, environment);
            _exit(127);
        }
        if (piped) close(through[1]); /* the reader is done when the last of the run's processes is */
        if (counters) {
            for (int i = 0; i < COUNTERS; i++) fds[i] = counter(child, counter_kind[i]);
            close(gate[0]);
            close(gate[1]); /* the child reads the end of the pipe and goes on */
        }
        if (most > 0) atomic_store(&w.due, start + (int64_t)(most * 1e9));
        atomic_store(&w.state, 1);

        int status = 0, ended = 0;
        struct rusage used, more;
        if (wait4(child, &status, 0, &used) < 0) die("wait4");
        int64_t end = now_ns(), last = end;
        if (atomic_load(&w.late)) ended = 1;
        else atomic_store(&w.due, left > 0 ? end + (int64_t)(left * 1e9) : NEVER);
        int64_t user = (int64_t)used.ru_utime.tv_sec * 1000000 + used.ru_utime.tv_usec;
        int64_t system = (int64_t)used.ru_stime.tv_sec * 1000000 + used.ru_stime.tv_usec;
        for (int ignored; wait4(-1, &ignored, 0, &more) > 0;) {
            last = now_ns();
            user += (int64_t)more.ru_utime.tv_sec * 1000000 + more.ru_utime.tv_usec;
            system += (int64_t)more.ru_stime.tv_sec * 1000000 + more.ru_stime.tv_usec;
            used.ru_minflt += more.ru_minflt;
            used.ru_majflt += more.ru_majflt;
            if (more.ru_maxrss > used.ru_maxrss) used.ru_maxrss = more.ru_maxrss;
        }
        if (!ended && atomic_load(&w.late)) ended = 2;
        atomic_store(&w.state, 2);
        long long after = energy(joules);
        pthread_join(watcher, NULL);
        if (piped) {
            pthread_join(reader, NULL);
            close(output.from);
            close(output.to);
        }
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
            fprintf(report_file,
                    "%lld\t%lld\t%lld\t%ld\t%ld\t%ld\t%d\t%lld\t%lld\t%lld\t%lld\t%lld\t%lld\t%lld\t%ld\t%ld\t%d\n",
                    (long long)(end - start), (long long)user, (long long)system, used.ru_maxrss, used.ru_minflt,
                    used.ru_majflt, WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status), counted[0],
                    counted[1], counted[2], counted[3], before, after, (long long)(last - end),
                    memory ? w.peak_kb : -1, memory ? w.most : -1, ended);
            fflush(report_file);
        }
    }
    return 0;
}
