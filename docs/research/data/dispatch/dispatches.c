/* dispatches.c: every instruction the fast loop of cig's VM dispatches, in order, counted by site and by pair of sites.
 *
 *   dispatches OFFSET SLOT OUT PROGRAM ARGS...
 *
 * OFFSET is where, in the file PROGRAM, the fast loop's one dispatch jump lies (`jmp *%rax`, two bytes): at it the word
 * of the instruction is in %ebx, its pc in %r15, and the address of the function's table of words at SLOT(%rsp). Both
 * numbers are read off a disassembly of the binary measured (see README.md); nothing is built into the VM.
 *
 * The program is run under ptrace with a breakpoint on that jump. At each stop the three values are read, the jump is
 * made for the program (%rip = %rax) and it goes on. A site is (table, pc). OUT gets one row for each pair of sites
 * that ran one after the other on a thread: table pc word table pc word count. The first site of the first row is 0 0 0.
 * No root is needed. A run is slower by some 2 microseconds a dispatch and executes what it executes without it.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/personality.h>
#include <sys/ptrace.h>
#include <sys/types.h>
#include <sys/user.h>
#include <sys/wait.h>
#include <unistd.h>

struct edge { uint64_t t0, t1; uint32_t pc0, pc1, w0, w1; uint64_t n; };
#define SLOTS (1u << 22)
static struct edge *table;

static void count(uint64_t t0, uint32_t pc0, uint32_t w0, uint64_t t1, uint32_t pc1, uint32_t w1) {
    uint64_t h = (t0 * 0x9e3779b97f4a7c15ull) ^ ((uint64_t)pc0 << 32) ^ (t1 * 0xc2b2ae3d27d4eb4full) ^ pc1;
    h ^= h >> 29; h *= 0xbf58476d1ce4e5b9ull; h ^= h >> 32;
    for (uint32_t i = (uint32_t)h & (SLOTS - 1);; i = (i + 1) & (SLOTS - 1)) {
        struct edge *e = &table[i];
        if (e->n == 0) { *e = (struct edge){t0, t1, pc0, pc1, w0, w1, 1}; return; }
        if (e->t0 == t0 && e->t1 == t1 && e->pc0 == pc0 && e->pc1 == pc1) { e->n++; return; }
    }
}

struct last { pid_t tid; uint64_t t; uint32_t pc, w; };
static struct last lasts[64];
static struct last *last_of(pid_t tid) {
    for (int i = 0; i < 64; i++) {
        if (lasts[i].tid == tid) return &lasts[i];
        if (lasts[i].tid == 0) { lasts[i].tid = tid; return &lasts[i]; }
    }
    fprintf(stderr, "dispatches: more than 64 threads\n"); exit(3);
}

static uint64_t base_of(pid_t pid, const char *program) {
    char path[64], line[4096], real[4096]; uint64_t lo = 0;
    if (!realpath(program, real)) { perror(program); exit(3); }
    snprintf(path, sizeof path, "/proc/%d/maps", pid);
    FILE *f = fopen(path, "r");
    while (f && fgets(line, sizeof line, f)) {
        unsigned long a, b, off; char perm[8], name[4096] = "";
        if (sscanf(line, "%lx-%lx %7s %lx %*s %*s %4095s", &a, &b, perm, &off, name) >= 4 && off == 0 && !strcmp(name, real)) { lo = a; break; }
    }
    if (f) fclose(f);
    if (!lo) { fprintf(stderr, "dispatches: %s is not mapped\n", real); exit(3); }
    return lo;
}

int main(int argc, char **argv) {
    if (argc < 5) { fprintf(stderr, "usage: dispatches OFFSET SLOT OUT PROGRAM ARGS...\n"); return 2; }
    uint64_t offset = strtoull(argv[1], 0, 16), slot = strtoull(argv[2], 0, 16);
    table = calloc(SLOTS, sizeof *table);
    pid_t child = fork();
    if (child == 0) {
        personality(ADDR_NO_RANDOMIZE);
        ptrace(PTRACE_TRACEME, 0, 0, 0);
        raise(SIGSTOP);
        execv(argv[4], argv + 4);
        _exit(127);
    }
    int st;
    waitpid(child, &st, 0);                                   /* the SIGSTOP */
    ptrace(PTRACE_SETOPTIONS, child, 0, PTRACE_O_TRACECLONE | PTRACE_O_TRACEEXEC | PTRACE_O_EXITKILL);
    ptrace(PTRACE_CONT, child, 0, 0);
    waitpid(child, &st, 0);                                   /* the exec */
    uint64_t at = base_of(child, argv[4]) + offset;
    errno = 0;
    long was = ptrace(PTRACE_PEEKTEXT, child, at, 0);
    if (errno || (was & 0xffff) != 0xe0ff) { fprintf(stderr, "dispatches: no `jmp *%%rax` at %lx (%lx)\n", at, was); kill(child, SIGKILL); return 3; }
    ptrace(PTRACE_POKETEXT, child, at, (was & ~0xffl) | 0xcc);
    ptrace(PTRACE_CONT, child, 0, 0);
    uint64_t events = 0; int code = 0;
    for (;;) {
        pid_t tid = waitpid(-1, &st, __WALL);
        if (tid < 0) break;
        if (WIFEXITED(st) || WIFSIGNALED(st)) {
            if (tid == child) { code = WIFEXITED(st) ? WEXITSTATUS(st) : 128 + WTERMSIG(st); break; }
            continue;
        }
        if (!WIFSTOPPED(st)) continue;
        int sig = WSTOPSIG(st);
        if (sig == SIGTRAP && (st >> 16) == 0) {
            struct user_regs_struct r;
            ptrace(PTRACE_GETREGS, tid, 0, &r);
            if (r.rip == at + 1) {
                errno = 0;
                uint64_t words = (uint64_t)ptrace(PTRACE_PEEKDATA, tid, r.rsp + slot, 0);
                struct last *l = last_of(tid);
                count(l->t, l->pc, l->w, words, (uint32_t)r.r15, (uint32_t)r.rbx);
                l->t = words; l->pc = (uint32_t)r.r15; l->w = (uint32_t)r.rbx;
                events++;
                r.rip = r.rax;
                ptrace(PTRACE_SETREGS, tid, 0, &r);
                ptrace(PTRACE_CONT, tid, 0, 0);
                continue;
            }
            ptrace(PTRACE_CONT, tid, 0, sig);
            continue;
        }
        if (sig == SIGTRAP) { ptrace(PTRACE_CONT, tid, 0, 0); continue; }       /* a clone or an exec event */
        if (sig == SIGSTOP && tid != child) { ptrace(PTRACE_CONT, tid, 0, 0); continue; }  /* a new thread's first stop */
        ptrace(PTRACE_CONT, tid, 0, sig);
    }
    FILE *out = fopen(argv[3], "w");
    fprintf(out, "table0\tpc0\tword0\ttable1\tpc1\tword1\tcount\n");
    for (uint32_t i = 0; i < SLOTS; i++)
        if (table[i].n)
            fprintf(out, "%lx\t%u\t%08x\t%lx\t%u\t%08x\t%lu\n", table[i].t0, table[i].pc0, table[i].w0, table[i].t1, table[i].pc1, table[i].w1, table[i].n);
    fclose(out);
    fprintf(stderr, "dispatches: %lu, exit %d\n", events, code);
    return code;
}
