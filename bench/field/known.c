// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
// known MEGABYTES: takes that much memory, writes to every page of it, prints `known MEGABYTES: ok`.
// measure.py holds the launcher's peak memory reading to it before anything is measured: the reading
// has to be the floor program's plus this amount.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>

int main(int argc, char **argv) {
    long megabytes = argc > 1 ? atol(argv[1]) : 0;
    if (megabytes <= 0 || megabytes > 4096) {
        fprintf(stderr, "known MEGABYTES (1 to 4096)\n");
        return 2;
    }
    size_t bytes = (size_t)megabytes << 20;
    unsigned char *block = mmap(NULL, bytes, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (block == MAP_FAILED) {
        perror("known: mmap");
        return 1;
    }
    memset(block, 0x5a, bytes);
    unsigned long sum = 0;
    for (size_t at = 0; at < bytes; at += 4096) sum += block[at];
    if (sum != 0x5aUL * (bytes / 4096)) return 1;
    printf("known %ld: ok\n", megabytes);
    return 0;
}
