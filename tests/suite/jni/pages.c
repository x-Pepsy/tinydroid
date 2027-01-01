// needs: libandroid.so
typedef unsigned long u64;
int getpid(void); int pthread_create(u64 *, void *, void *(*)(void *), void *); int pthread_join(u64, void **);
int pthread_key_create(unsigned *, void (*)(void *)); int pthread_key_delete(unsigned); int pthread_setspecific(unsigned, const void *); void *pthread_getspecific(unsigned);
extern char **environ; char *getenv(const char *); int setenv(const char *, const char *, int); int unsetenv(const char *);
void *mmap(void *, u64, int, int, int, long); int pipe(int *); long write(int, const void *, u64); int close(int);
static int n;
static void *who(void *a) { return (void *) (u64) getpid(); }
/* the number as a thread of this library has it, and how often this copy of it was asked */
int Java_id_tinydroid_suite_Pages_count(void *env, void *cls) { u64 t; void *r = 0; if (pthread_create(&t, 0, who, 0) || pthread_join(t, &r)) return -1; return (int) (u64) r * 100 + ++n; }
/* A process has 128 keys for what a thread keeps for itself, and libc needs some. Each of them gets this many, and says how many were right. */
enum { MANY = 90 };
static unsigned key[MANY]; static long ended, late;
static void done(void *a) { ended += (long) a; if (a == (void *) 7) { late = (long) pthread_getspecific(key[7]); pthread_setspecific(key[6], (void *) 1000); } }
static void *keep(void *a) {
	long ok = 0;
	for (long i = 0; i < MANY; i++) if (!pthread_getspecific(key[i])) pthread_setspecific(key[i], (void *) i);
	for (long i = 0; i < MANY; i++) ok += pthread_getspecific(key[i]) == (void *) i;
	return (void *) ok;
}
int Java_id_tinydroid_suite_Pages_keys(void *env, void *cls, unsigned char hold) {
	u64 t; void *r = 0; unsigned k; int bad = 0;
	for (int i = 0; i < MANY; i++) if (pthread_key_create(&key[i], done)) return -1;
	if (pthread_create(&t, 0, keep, 0) || pthread_join(t, &r)) return -2;
	/* its values are gone through at its end, also one that came only then; the one that is just looked at is empty by then */
	if ((long) r != MANY) return (int) (long) r;
	if (ended != MANY * (MANY - 1) / 2 + 1000 || late) return -3;
	pthread_setspecific(key[5], &t);
	if (pthread_getspecific(key[5]) != &t) bad++;
	if (pthread_key_delete(key[5]) || pthread_getspecific(key[5]) || !pthread_setspecific(key[5], &t) || !pthread_key_delete(key[5])) bad++;
	/* the next one that has its place begins empty */
	if (pthread_key_create(&k, 0) || pthread_getspecific(k)) bad++;
	pthread_key_delete(k);
	if (!hold) for (int i = 0; i < MANY; i++) if (i != 5) pthread_key_delete(key[i]);
	return bad ? -4 : MANY;
}
/* memory of this process, so much that whoever comes next does not fill the hole, and whether there is any at a place */
long Java_id_tinydroid_suite_Pages_room(void *env, void *cls) { char *p = mmap(0, 64 << 20, 3, 0x4022, -1, 0); if (p == (void *) -1) return 0; p[5000] = 1; return (long) p + 5000; }
unsigned char Java_id_tinydroid_suite_Pages_there(void *env, void *cls, long at) { int p[2]; if (pipe(p)) return 2; long n = write(p[1], (void *) at, 1); close(p[0]); close(p[1]); return n == 1; }
/* A variable of this process: what it was before, 0 for none, and whether the list says the same afterwards */
int Java_id_tinydroid_suite_Pages_variable(void *env, void *cls, int to) {
	const char *was = getenv("PAGES"); char v[2] = { (char) ('0' + to), 0 }; int r = was ? *was - '0' : 0, n = 0;
	if (to ? setenv("PAGES", v, 1) : unsetenv("PAGES")) return -1;
	for (char **e = environ; *e; e++) if (e[0][0] == 'P' && e[0][1] == 'A' && e[0][2] == 'G' && e[0][5] == '=') n += e[0][6] == v[0] ? 1 : 10;
	return n == (to != 0) && getenv("PATH") ? r : -2;
}
/* fills a window with one colour */
typedef struct { int w, h, stride, format; void *bits; unsigned more[6]; } buf;
void *ANativeWindow_fromSurface(void *, void *); void ANativeWindow_release(void *); int ANativeWindow_setBuffersGeometry(void *, int, int, int); int ANativeWindow_lock(void *, buf *, void *); int ANativeWindow_unlockAndPost(void *);
unsigned char Java_id_tinydroid_suite_Pages_paint(void *env, void *cls, void *surface, int color) {
	void *w = ANativeWindow_fromSurface(env, surface); buf b = { 0 };
	if (!w || ANativeWindow_setBuffersGeometry(w, 0, 0, 1) || ANativeWindow_lock(w, &b, 0)) return 0;
	for (int i = 0; i < b.stride * b.h; i++) ((unsigned *) b.bits)[i] = color;
	int r = ANativeWindow_unlockAndPost(w); ANativeWindow_release(w);
	return r == 0;
}
int kill(int, int);
int Java_id_tinydroid_suite_Pages_kill(void *env, void *cls, int pid, int sig) { return kill(pid, sig); }
/* A child that ends after a while, when somebody else has had a turn. How often this process has heard of the end of one, whoever's it was */
struct action { int flags; void (*fn)(int); u64 mask; void (*restorer)(void); };
int fork(void) __attribute__((returns_twice)); int execve(const char *, char *const *, char *const *); int waitpid(int, int *, int); void _exit(int); int usleep(unsigned); int sigaction(int, const struct action *, struct action *);
static volatile int rang;
static void bell(int s) { rang++; }
int Java_id_tinydroid_suite_Pages_child(void *env, void *cls, unsigned char make) {
	struct action a = { 0x10000000, make ? bell : 0 }; int s, was = rang;
	if (sigaction(17, &a, 0)) return -1;
	if (!make) return rang;
	int pid = fork();
	if (!pid) { char *v[] = { "sleep", "0.3", 0 }; execve("/system/bin/sleep", v, environ); _exit(1); }
	if (pid < 0 || waitpid(pid, &s, 0) != pid || s) return -2;
	for (int i = 0; i < 1000 && rang == was; i++) usleep(1000);
	return rang;
}
