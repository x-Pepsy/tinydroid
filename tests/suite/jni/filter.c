// needs: libc.so program
// Filters for system calls (seccomp) in a program of its own. 42: everything is as on Linux; otherwise the number of the check that was not.
typedef unsigned long u64; typedef unsigned u32;
struct ins { unsigned short code; unsigned char jt, jf; u32 k; };
struct prog { unsigned short n; struct ins *p; };
struct action { int flags; void (*fn)(int, int *, u64 *); u64 mask; void (*restorer)(void); };
long syscall(long, ...), read(int, void *, u64), write(int, const void *, u64); int prctl(int, ...), *__errno(void), fork(void) __attribute__((returns_twice)), waitpid(int, int *, int), execve(const char *, char *const *, char *const *), open(const char *, int, ...), close(int), usleep(unsigned);
int pthread_create(long *, void *, void *(*)(void *), void *), pthread_join(long, void **), sigaction(int, const struct action *, struct action *), strcmp(const char *, const char *), sigprocmask(int, const u64 *, u64 *);
char *strstr(const char *, const char *); void _exit(int), abort(void), __libc_init(void *, void *, int (*)(int, char **, char **), void *);
#define OK(x) do { n++; if (!(x)) return n; } while (0)
#define PARENT 173
#define USER 155
#define DUP 23
#define TID 178
#define ERR(e) (0x50000 | (e))
#define TRAP 0x30000
#define KILL 0x80000000u
#define ALLOW 0x7fff0000
static int put(int nr, u32 what, int flags) {
    struct ins p[] = { { 0x20, 0, 0, 4 }, { 0x15, 1, 0, 0xc00000b7 }, { 6, 0, 0, KILL }, { 0x20, 0, 0, 0 }, { 0x15, 0, 1, nr }, { 6, 0, 0, what }, { 6, 0, 0, ALLOW } }; struct prog g = { 7, p };
    return flags < 0 ? prctl(22, 2, &g) : syscall(277, 1, flags, &g);
}
/** Is this what the call says? */
static int says(long nr, int err) { *__errno() = 0; return syscall(nr, 0) == -1 && *__errno() == err; }
/** Has the image a shell that is a program? That one is held back like any other, and ends when it asks for its group. The one that is built in makes no system calls, so nothing could hold it back. */
static int shell(void) { int f = open("/system/bin/sh", 0); long n = syscall(62, f, 0, 2); syscall(57, f); return n > 65536; }
static int status(const char *what) { static char b[4096]; int f = open("/proc/self/status", 0); long k = read(f, b, 4095); close(f); if (k < 0) return 0; b[k] = 0; return !!strstr(b, what); }
static volatile int seen; static u64 at;
static void sys(int s, int *i, u64 *u) {
    // (ucontext: 176 bytes, the address of a fault, 31 registers, the stack and the program counter)
    u64 *x = u + 23; seen = s == 31 && i[0] == 31 && i[1] == 77 && i[2] == 1 && *(u64 *)(i + 4) == x[32] && i[6] == (int)x[8] && i[7] == (int)0xc00000b7 && x[0] == 5 && ((u32 *)x[32])[-1] == 0xd4000001; at = x[32]; x[0] = 777;
}
static void *heir(void *x) { return (void *)(long)(says(PARENT, 1234) && prctl(21) == 2 && prctl(39, 0, 0, 0, 0) == 1); }
static void *gone(void *x) { if (put(USER, 0, 0)) return (void *)1; syscall(USER); return (void *)2; }
static volatile int go, tid;
static void *other(void *x) { if (x && put(PARENT, ERR(3), 0)) return 0; tid = syscall(TID); while (!go) usleep(1000); return (void *)(long)says(DUP, 55); }
static int rules(char *me, char **e) {
    int n = 0, st; u32 a; void *r; long t;
    // nobody gets rid of rights that a program may get back
    OK(prctl(21) == 0 && prctl(39, 0, 0, 0, 0) == 0 && status("NoNewPrivs:\t0\nSeccomp:\t0\n")); OK(put(PARENT, ERR(1), 0) == -1 && *__errno() == 13); OK(put(PARENT, ERR(1), -1) == -1 && *__errno() == 13); OK(syscall(PARENT) > 0);
    OK(prctl(38, 0, 0, 0, 0) == -1 && *__errno() == 22); OK(prctl(38, 1, 0, 0, 0) == 0 && prctl(39, 0, 0, 0, 0) == 1);
    // what is not there says so
    OK(prctl(9999, 1, 2, 3, 4) == -1 && *__errno() == 22); a = ERR(0); OK(syscall(277, 2, 0, &a) == 0); a = 0x7fc00000; OK(syscall(277, 2, 0, &a) == -1 && *__errno() == 95); OK(syscall(277, 7, 0, 0) == -1 && *__errno() == 22);
    OK(put(PARENT, ERR(1), 8) == -1 && *__errno() == 22); struct ins bad = { 0x20, 0, 0, 0 }; struct prog g = { 1, &bad }; OK(syscall(277, 1, 0, &g) == -1 && *__errno() == 22); OK(syscall(277, 1, 0, 0) == -1 && *__errno() == 14); g.p = 0; OK(syscall(277, 1, 0, &g) == -1 && *__errno() == 14); OK(prctl(21) == 0);
    // an error instead of an answer, and only there
    OK(put(PARENT, ERR(1234), -1) == 0 && prctl(21) == 2 && status("NoNewPrivs:\t1\nSeccomp:\t2\n")); OK(says(PARENT, 1234) && syscall(TID) > 0);
    // all 64 bits of an argument
    struct ins p[] = { { 0x20, 0, 0, 0 }, { 0x15, 0, 5, DUP }, { 0x20, 0, 0, 16 }, { 0x15, 0, 3, 1 }, { 0x20, 0, 0, 20 }, { 0x15, 0, 1, 2 }, { 6, 0, 0, ERR(66) }, { 6, 0, 0, ALLOW } }; struct prog q = { 8, p }; OK(syscall(277, 1, 0, &q) == 0);
    OK(syscall(DUP, 0x200000001) == -1 && *__errno() == 66); int f = syscall(DUP, 1); OK(f > 2); close(f);
    // a signal: the handler sees which call it was, and its answer counts
    struct action h = { 4, sys }; OK(sigaction(31, &h, 0) == 0 && put(USER, TRAP | 77, 0) == 0); OK(syscall(USER, 5) == 777 && seen && at);
    // those who come later have it, too
    OK(pthread_create(&t, 0, heir, 0) == 0 && pthread_join(t, &r) == 0 && r == (void *)1);
    int pid = fork(); if (pid == 0) _exit(says(PARENT, 1234) && syscall(USER, 5) == 777 && put(DUP, ERR(7), 0) == 0 && says(DUP, 7) ? 11 : 1); OK(pid > 0 && waitpid(pid, &st, 0) == pid && st == 11 << 8); f = syscall(DUP, 1); OK(f > 2); close(f);
    pid = fork(); if (pid == 0) { char *v[] = { me, "sisa", 0 }; execve(me, v, e); _exit(1); } OK(waitpid(pid, &st, 0) == pid && st == 9 << 8);
    pid = fork(); if (pid == 0) { char *v[] = { "sh", "-c", "exit 3", 0 }; execve("/system/bin/sh", v, e); _exit(*__errno()); } OK(waitpid(pid, &st, 0) == pid && st == (shell() ? 31 : 13 << 8));
    // the end: of a child, and of a thread alone
    pid = fork(); if (pid == 0) { put(DUP, KILL, 0); syscall(DUP, 1); _exit(1); } OK(waitpid(pid, &st, 0) == pid && st == 31);
    pid = fork(); if (pid == 0) { u64 m = 1ul << 30; sigprocmask(0, &m, 0); syscall(USER, 5); _exit(1); } OK(waitpid(pid, &st, 0) == pid && st == 31);
    OK(pthread_create(&t, 0, gone, 0) == 0 && pthread_join(t, &r) == 0 && r != (void *)1 && r != (void *)2);
    // all threads at once, or none if one of them has gone its own way
    OK(pthread_create(&t, 0, other, 0) == 0); while (!tid) usleep(1000); OK(put(DUP, ERR(55), 1) == 0); go = 1; OK(pthread_join(t, &r) == 0 && r == (void *)1 && says(DUP, 55));
    go = tid = 0; OK(pthread_create(&t, 0, other, (void *)1) == 0); while (!tid) usleep(1000); OK(put(TID, ERR(9), 1) == tid && syscall(TID) > 0); go = 1; pthread_join(t, &r);
    // and what becomes another program itself
    char *v[] = { me, "sisa", "42", 0 }; execve(me, v, e); return n + 1;
}
static void *busy(void *x) { for (;;) usleep(1000); }
static int run(int n, char **a, char **e) {
    long t; if (n < 2) return 1;
    if (!strcmp(a[1], "aturan")) return rules(a[0], e);
    // what is left for a program that somebody with filters has started
    if (!strcmp(a[1], "sisa")) return prctl(39, 0, 0, 0, 0) == 1 && prctl(21) == 2 && says(PARENT, 1234) ? n > 2 ? 42 : 9 : 8;
    if (!strcmp(a[1], "ketat")) { char b; prctl(22, 1); if (read(0, &b, 1) == 1) write(1, &b, 1); syscall(PARENT); return 1; }
    // the end, with others that would go on: by the filter itself, and by a signal that nobody hears
    prctl(38, 1, 0, 0, 0); pthread_create(&t, 0, busy, 0); if (put(PARENT, strcmp(a[1], "mati") ? TRAP : KILL, 0)) return 2; write(1, "x", 1); syscall(PARENT); return 1;
}
__asm__(".globl _start\n_start: mov x29, #0\nmov x30, #0\nmov x0, sp\nb begin\n");
__attribute__((used)) void begin(void *args) { static void *none[4]; static struct { void *a, *b, *c; } s = { none, none, none }; __libc_init(args, 0, run, &s); }
