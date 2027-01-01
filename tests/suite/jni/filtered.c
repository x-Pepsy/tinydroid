// Filters for system calls (seccomp) in an app: each thread has its own, and there is no way back, so all of this is done by threads that end. No NDK needed.
typedef unsigned long u64; typedef unsigned u32;
struct ins { unsigned short code; unsigned char jt, jf; u32 k; };
struct prog { unsigned short n; struct ins *p; };
struct action { int flags; void (*fn)(int, int *, u64 *); u64 mask; void (*restorer)(void); };
long syscall(long, ...); int prctl(int, ...), *__errno(void), fork(void) __attribute__((returns_twice)), waitpid(int, int *, int), execve(const char *, char *const *, char *const *), getaddrinfo(const char *, const char *, const void *, void **);
int pthread_create(long *, void *, void *(*)(void *), void *), pthread_join(long, void **), sigaction(int, const struct action *, struct action *); void _exit(int); extern char **environ;
#define OK(x) do { n++; if (!(x)) return n; } while (0)
#define PARENT 173
#define USER 155
#define DUP 23
#define SOCKET 198
#define ERR(e) (0x50000 | (e))
/** Has the image a shell that is a program? That one is held back like any other, and ends when it asks for its group. The one that is built in makes no system calls, so nothing could hold it back. */
static int shell(void) { int f = syscall(56, -100, "/system/bin/sh", 0); long n = syscall(62, f, 0, 2); syscall(57, f); return n > 65536; }
static int put(int nr, u32 what) { struct ins p[] = { { 0x20, 0, 0, 0 }, { 0x15, 0, 1, nr }, { 6, 0, 0, what }, { 6, 0, 0, 0x7fff0000 } }; struct prog g = { 4, p }; return syscall(277, 1, 0, &g); }
static int says(long nr, int err) { *__errno() = 0; return syscall(nr, 0) == -1 && *__errno() == err; }
static void sys(int s, int *i, u64 *u) { u[23] = i[6] == USER && i[1] == 77 ? 777 : 1; }
static void *none(void *x) { return (void *)(long)(prctl(21) == 0 && syscall(PARENT) > 0); }
static void *heir(void *x) { return (void *)(long)(prctl(21) == 2 && says(PARENT, 1234)); }
static long all(char *me) {
    int n = 0, st, pid; long t; void *r;
    OK(put(PARENT, ERR(1)) == -1 && *__errno() == 13); OK(prctl(38, 1, 0, 0, 0) == 0 && put(PARENT, ERR(1234)) == 0); OK(says(PARENT, 1234) && prctl(21) == 2);
    struct action h = { 4, sys }, was; sigaction(31, &h, &was); OK(put(USER, 0x30000 | 77) == 0 && syscall(USER) == 777);
    OK(pthread_create(&t, 0, heir, 0) == 0 && pthread_join(t, &r) == 0 && r == (void *)1);
    // children: they have it, what they add is theirs, and their end is not that of the app
    pid = fork(); if (pid == 0) _exit(says(PARENT, 1234) && syscall(USER) == 777 && put(DUP, ERR(7)) == 0 && says(DUP, 7) ? 11 : 1); OK(pid > 0 && waitpid(pid, &st, 0) == pid && st == 11 << 8); int f = syscall(DUP, 1); OK(f > 2); syscall(57, f);
    pid = fork(); if (pid == 0) { put(DUP, 0x80000000u); syscall(DUP, 1); _exit(1); } OK(waitpid(pid, &st, 0) == pid && st == 31);
    pid = fork(); if (pid == 0) { char *v[] = { me, "sisa", 0 }; execve(me, v, environ); _exit(1); } OK(waitpid(pid, &st, 0) == pid && st == 9 << 8);
    pid = fork(); if (pid == 0) { char *v[] = { "sh", "-c", "exit 3", 0 }; execve("/system/bin/sh", v, environ); _exit(*__errno()); } OK(waitpid(pid, &st, 0) == pid && st == (shell() ? 31 : 13 << 8));
    // without sockets nobody asks for a name either
    void *l; OK(put(SOCKET, ERR(13)) == 0 && says(SOCKET, 13) && getaddrinfo("nobody.invalid", 0, 0, &l) == 11);
    sigaction(31, &was, 0); return 0;
}
static void *first(void *me) { return (void *)all(me); }
int Java_id_tinydroid_suite_Native_filters(void **env, void *c, void *s) {
    const char *(*text)(void *, void *, char *) = ((void **)*env)[169]; const char *me = text(env, s, 0); long t; void *r; int n = 100;
    OK(pthread_create(&t, 0, first, (void *)me) == 0 && pthread_join(t, &r) == 0); if (r) return (long)r;
    // and nobody else has heard of it
    OK(prctl(21) == 0 && syscall(PARENT) > 0); OK(pthread_create(&t, 0, none, 0) == 0 && pthread_join(t, &r) == 0 && r == (void *)1); return 0;
}
/** This thread of Java gives something up, and what it says then */
int Java_id_tinydroid_suite_Native_giveUp(void *env, void *c, int nr, int err) { return put(nr, ERR(err)); }
int Java_id_tinydroid_suite_Native_mode(void *env, void *c) { return prctl(21) * 10 + says(PARENT, 1234); }
