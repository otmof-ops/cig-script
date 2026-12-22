/* SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) */
/* SPDX-License-Identifier: FSL-1.1-ALv2 */
/* timed UID GID PROGRAM ARGS...
 *
 * Prints the wall time of one run of PROGRAM as UID and GID, in nanoseconds,
 * from just before it is started until it has exited and been reaped, and its
 * exit code. It keeps its core busy for 3 ms first: a run of a millisecond
 * started on an idle core is timed as much by how far that core's clock had
 * fallen as by the program. The run's streams are the null device. */
#define _GNU_SOURCE
#include <fcntl.h>
#include <grp.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static long since(const struct timespec *a) {
    struct timespec b;
    clock_gettime(CLOCK_MONOTONIC, &b);
    return (b.tv_sec - a->tv_sec) * 1000000000L + b.tv_nsec - a->tv_nsec;
}

int main(int argc, char **argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: timed UID GID PROGRAM ARGS...\n");
        return 125;
    }
    uid_t uid = (uid_t)atol(argv[1]);
    gid_t gid = (gid_t)atol(argv[2]);
    struct timespec from;
    volatile unsigned long spun = 0;
    clock_gettime(CLOCK_MONOTONIC, &from);
    while (since(&from) < 3000000L)
        for (int i = 0; i < 1000; i++) spun += (unsigned long)i;
    clock_gettime(CLOCK_MONOTONIC, &from);
    pid_t pid = vfork();
    if (pid < 0) return 125;
    if (pid == 0) {
        int null = open("/dev/null", O_RDWR);
        if (null < 0 || dup2(null, 0) < 0 || dup2(null, 1) < 0 || dup2(null, 2) < 0) _exit(125);
        if (setgroups(0, NULL) != 0 || setresgid(gid, gid, gid) != 0 || setresuid(uid, uid, uid) != 0) _exit(125);
        execv(argv[3], argv + 3);
        _exit(125);
    }
    int status;
    if (waitpid(pid, &status, 0) != pid) return 125;
    long took = since(&from);
    printf("%ld %d\n", took, WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status));
    return 0;
}
