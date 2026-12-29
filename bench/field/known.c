// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
// known MEGABYTES [MILLISECONDS]: takes that much memory, writes to every page of it, prints
// `known MEGABYTES: ok`. measure.py holds the launcher's peak memory reading to it before anything is
// measured: the reading has to be the floor program's plus this amount.
//
// With MILLISECONDS a second process takes as much at the same time, and burns its processor for as long after
// the first has ended. So the reading of all processes together has to be twice that of one, the run has to be
// over that much later than the program, and the processor time has to hold what was burned.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>

static long now_ms(clockid_t clock) {
    struct timespec t;
    clock_gettime(clock, &t);
    return t.tv_sec * 1000 + t.tv_nsec / 1000000;
}

static int take(size_t bytes) {
    unsigned char *block = mmap(NULL, bytes, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (block == MAP_FAILED) {
        perror("known: mmap");
        return 1;
    }
    memset(block, 0x5a, bytes);
    unsigned long sum = 0;
    for (size_t at = 0; at < bytes; at += 4096) sum += block[at];
    return sum != 0x5aUL * (bytes / 4096);
}

int main(int argc, char **argv) {
    long megabytes = argc > 1 ? atol(argv[1]) : 0, milliseconds = argc > 2 ? atol(argv[2]) : 0;
    if (megabytes <= 0 || megabytes > 4096 || milliseconds < 0) {
        fprintf(stderr, "known MEGABYTES (1 to 4096) [MILLISECONDS]\n");
        return 2;
    }
    size_t bytes = (size_t)megabytes << 20;
    int first_ends[2], second_has[2];
    char byte = 0;
    if (milliseconds > 0) {
        if (pipe(first_ends) != 0 || pipe(second_has) != 0) return 1;
        pid_t second = fork();
        if (second < 0) return 1;
        if (second == 0) {
            close(first_ends[1]);
            close(second_has[0]);
            if (take(bytes) || write(second_has[1], &byte, 1) != 1) _exit(1);
            if (read(first_ends[0], &byte, 1) != 0) _exit(1); /* the end of the pipe: the first has ended */
            long until = now_ms(CLOCK_MONOTONIC) + milliseconds;
            while (now_ms(CLOCK_MONOTONIC) < until) continue;
            _exit(0);
        }
        close(first_ends[0]);
        close(second_has[1]);
    }
    if (take(bytes)) return 1;
    if (milliseconds > 0) {
        if (read(second_has[0], &byte, 1) != 1) return 1;
        struct timespec both = {0, 30000000}; /* 30 ms with both: more than one look */
        nanosleep(&both, NULL);
    }
    printf("known %ld: ok\n", megabytes);
    return 0;
}
