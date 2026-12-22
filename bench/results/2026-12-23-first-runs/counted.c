/* SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) */
/* SPDX-License-Identifier: FSL-1.1-ALv2 */
/* counted UID GID own|all OUT PMU PROGRAM ARGS...
 *
 * Runs PROGRAM as UID and GID and writes to OUT the instructions it executed,
 * "USER KERNEL\n", from its exec to its end:
 *
 *   own   the process, every thread of it, and no process it starts
 *   all   the process and everything it starts, for as long as it runs itself
 *
 * `perf stat` counts the second; its --no-inherit leaves out the process's own
 * threads too, and cig runs a script on one. PMU is the number in
 * /sys/bus/event_source/devices/cpu_core/type on a processor with two kinds of
 * core, and 0 on any other. It has to run as root where the kernel keeps
 * counting for root. Its exit code is PROGRAM's, 128 and the signal, or 125 for
 * a failure of its own. */
#define _GNU_SOURCE
#include <errno.h>
#include <grp.h>
#include <linux/perf_event.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

static void fail(const char *what) {
    fprintf(stderr, "counted: %s: %s\n", what, strerror(errno));
    exit(125);
}

static int opened(pid_t pid, uint64_t pmu, int kernel, int own) {
    struct perf_event_attr a;
    memset(&a, 0, sizeof a);
    a.size = sizeof a;
    a.type = PERF_TYPE_HARDWARE;
    a.config = pmu << 32 | PERF_COUNT_HW_INSTRUCTIONS;
    a.disabled = 1;
    a.enable_on_exec = 1;
    a.inherit = 1;
    a.inherit_thread = own;
    a.exclude_user = kernel;
    a.exclude_kernel = !kernel;
    a.exclude_hv = 1;
    a.read_format = PERF_FORMAT_TOTAL_TIME_ENABLED | PERF_FORMAT_TOTAL_TIME_RUNNING;
    int fd = (int)syscall(SYS_perf_event_open, &a, pid, -1, -1, PERF_FLAG_FD_CLOEXEC);
    if (fd < 0) fail("perf_event_open");
    return fd;
}

static uint64_t value(int fd) {
    uint64_t v[3];
    if (read(fd, v, sizeof v) != sizeof v) fail("read");
    if (v[1] != v[2]) {
        fprintf(stderr, "counted: the counter was shared or the run left its cores\n");
        exit(125);
    }
    return v[0];
}

int main(int argc, char **argv) {
    if (argc < 7) {
        fprintf(stderr, "usage: counted UID GID own|all OUT PMU PROGRAM ARGS...\n");
        return 125;
    }
    uid_t uid = (uid_t)atol(argv[1]);
    gid_t gid = (gid_t)atol(argv[2]);
    int own = strcmp(argv[3], "own") == 0;
    uint64_t pmu = strtoull(argv[5], NULL, 10);
    int go[2];
    if (pipe(go) != 0) fail("pipe");
    pid_t pid = fork();
    if (pid < 0) fail("fork");
    if (pid == 0) {
        char c;
        close(go[1]);
        if (read(go[0], &c, 1) != 1) _exit(125);
        close(go[0]);
        if (setgroups(0, NULL) != 0 || setresgid(gid, gid, gid) != 0 || setresuid(uid, uid, uid) != 0) fail("setresuid");
        execv(argv[6], argv + 6);
        fail(argv[6]);
    }
    close(go[0]);
    int user = opened(pid, pmu, 0, own), kernel = opened(pid, pmu, 1, own);
    if (write(go[1], "g", 1) != 1) fail("write");
    close(go[1]);
    int status;
    while (waitpid(pid, &status, 0) < 0)
        if (errno != EINTR) fail("waitpid");
    FILE *out = fopen(argv[4], "w");
    if (!out) fail(argv[4]);
    fprintf(out, "%llu %llu\n", (unsigned long long)value(user), (unsigned long long)value(kernel));
    if (fclose(out) != 0) fail("fclose");
    return WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status);
}
