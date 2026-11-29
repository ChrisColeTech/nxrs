/* The 32-bit host's end-to-end fixture (A32-W5): a freestanding ARMv8-A A32 program that nxrs-build a32-build
   --fixture compiles with clang, translates with translator3ds (Switch32) and compiles again into fixture.dll; the
   headless runner nxos-boot32 runs it as it runs a game, through nn::init::Start(main handle, 0, A, B).
   Each check prints "check <name> ok" or "check <name> FAIL <value>" with OutputDebugString; Start returns the
   number of failed checks in r0. Two guest threads exercise the thread, lock, condition variable, address and
   event SVCs, the exclusive monitor (ldrex/strex from __atomic) and the counter. */

typedef unsigned int u32;
typedef int s32;
typedef unsigned long long u64;
typedef long long s64;

struct regs {
    u32 r[5];
};

/* an SVC with r0-r4 in and out */
#define SVC(num, g) do { \
    register u32 a0 __asm__("r0") = (g)->r[0]; \
    register u32 a1 __asm__("r1") = (g)->r[1]; \
    register u32 a2 __asm__("r2") = (g)->r[2]; \
    register u32 a3 __asm__("r3") = (g)->r[3]; \
    register u32 a4 __asm__("r4") = (g)->r[4]; \
    __asm__ volatile("svc #" #num : "+r"(a0), "+r"(a1), "+r"(a2), "+r"(a3), "+r"(a4) : : "memory"); \
    (g)->r[0] = a0; (g)->r[1] = a1; (g)->r[2] = a2; (g)->r[3] = a3; (g)->r[4] = a4; \
} while (0)

#define CUR_PROCESS 0xFFFF8001u
#define WAITERS 0x40000000u

void *memset(void *d, int c, u32 n) {
    volatile unsigned char *p = d;
    while (n--) *p++ = (unsigned char)c;
    return d;
}

void *memcpy(void *d, const void *s, u32 n) {
    volatile unsigned char *p = d;
    const unsigned char *q = s;
    while (n--) *p++ = *q++;
    return d;
}

static u32 length(const char *s) {
    u32 n = 0;
    while (s[n]) n++;
    return n;
}

static void say(const char *s) {
    struct regs g = {{(u32)s, length(s)}};
    SVC(0x27, &g);
}

static char line[96];
static u32 failures;

static void check(const char *name, int ok, u32 value) {
    u32 n = 0;
    const char *head = "check ";
    while (*head) line[n++] = *head++;
    while (*name && n < 60) line[n++] = *name++;
    if (ok) {
        line[n++] = ' '; line[n++] = 'o'; line[n++] = 'k';
    } else {
        const char *f = " FAIL 0x";
        while (*f) line[n++] = *f++;
        for (int i = 28; i >= 0; i -= 4) line[n++] = "0123456789abcdef"[(value >> i) & 15];
        failures++;
    }
    line[n] = 0;
    say(line);
}

/* SDK functions the os layer takes over by name (A32-W7: the AAPCS32 adapters in front of its 64-bit host
   functions). Each one's own body here answers wrong, so a takeover that does not happen fails its check. */
struct language_code { char s[8]; };
struct calendar_time { short year; char month, day, hour, minute, second, pad; };
u32 query_rom_cache(u32 *out) __asm__("_ZN2nn2fs22QueryMountRomCacheSizeEPj");
struct language_code make_language(s32 language) __asm__("_ZN2nn8settings12LanguageCode4MakeENS0_8LanguageE");
u32 open_default_display(void **out) __asm__("_ZN2nn2vi18OpenDefaultDisplayEPPNS0_7DisplayE");
__attribute__((pcs("aapcs-vfp"))) float out_volume(const void *out) __asm__("_ZN2nn5audio17GetAudioOutVolumeEPKNS0_8AudioOutE");
struct calendar_time calendar_utc(const s64 *posix) __asm__("_ZN2nn4time19ToCalendarTimeInUtcERKNS0_9PosixTimeE");

__attribute__((noinline)) u32 query_rom_cache(u32 *out) { *out = 0xBAD; return 0xBAD; }
__attribute__((noinline)) struct language_code make_language(s32 language) {
    struct language_code c = {{'b', 'a', 'd', (char)language}};
    return c;
}
__attribute__((noinline)) u32 open_default_display(void **out) { *out = 0; return 0xBAD; }
__attribute__((noinline, pcs("aapcs-vfp"))) float out_volume(const void *out) { (void)out; return 0.25f; }
__attribute__((noinline)) struct calendar_time calendar_utc(const s64 *posix) {
    struct calendar_time t = {(short)*posix};
    return t;
}

static void host_functions(void) {
    /* size_t* out: the 64-bit function writes 8 bytes, the adapter 4 (the next word keeps its value) */
    u32 (*volatile qrc)(u32 *) = query_rom_cache;
    volatile u32 size[2] = {0, 0xAAAAAAAAu};
    u32 rc = qrc((u32 *)size);
    check("host-size_t-out", rc == 0 && size[0] == 0x1000 && size[1] == 0xAAAAAAAAu, size[0]);
    /* an 8-byte aggregate result: a hidden r0 here, x0 there; the argument in r1 */
    struct language_code (*volatile mk)(s32) = make_language;
    struct language_code en = mk(1);
    check("host-hidden-result", en.s[0] == 'e' && en.s[1] == 'n' && en.s[2] == '-' && en.s[4] == 'S' && en.s[5] == 0,
          (u32)en.s[0] << 24 | (u32)en.s[1] << 16 | (u32)en.s[2] << 8 | (u32)en.s[3]);
    /* Display**: 4 bytes written, a kernel-region object */
    u32 (*volatile odd)(void **) = open_default_display;
    void *volatile disp[2] = {0, (void *)0xAAAAAAAAu};
    rc = odd((void **)disp);
    check("host-pointer-out", rc == 0 && (u32)disp[0] >= 0x7C000000u && (u32)disp[0] < 0x7E000000u &&
          (u32)disp[1] == 0xAAAAAAAAu, (u32)disp[0]);
    /* a float result in s0 (AAPCS-VFP): an unknown AudioOut's volume is 1.0 */
    __attribute__((pcs("aapcs-vfp"))) float (*volatile vol)(const void *) = out_volume;
    union { float f; u32 u; } v = {vol((const void *)0x1234)};
    check("host-float-result", v.u == 0x3F800000u, v.u);
    /* a const reference in, a hidden-r0 aggregate out: 951782400 is 2000-02-29 00:00:00 UTC */
    struct calendar_time (*volatile cal)(const s64 *) = calendar_utc;
    s64 posix = 951782400;
    struct calendar_time t = cal(&posix);
    check("host-calendar", t.year == 2000 && t.month == 2 && t.day == 29 && t.hour == 0 && t.minute == 0,
          (u32)t.year << 16 | (u32)t.month << 8 | (u32)t.day);
}

static u64 get_info(u32 type, u32 handle, u32 sub, u32 *result) {
    struct regs g = {{sub, type, handle, 0}};
    SVC(0x29, &g);
    *result = g.r[0];
    return g.r[1] | (u64)g.r[2] << 32;
}

static inline u64 cntpct(void) {
    u32 lo, hi;
    __asm__ volatile("mrrc p15, 0, %0, %1, c14" : "=r"(lo), "=r"(hi));
    return (u64)hi << 32 | lo;
}

static inline u32 tpidruro(void) {
    u32 v;
    __asm__ volatile("mrc p15, 0, %0, c13, c0, 3" : "=r"(v));
    return v;
}

/* the lock SVCs' results and how often each ran */
static volatile u32 arbitrate_locks, arbitrate_unlocks, arbitrate_result;

/* Horizon's mutex word: the owner's handle, WAITERS when someone waits */
static void lock(volatile u32 *m, u32 tag) {
    for (;;) {
        u32 cur = 0;
        if (__atomic_compare_exchange_n(m, &cur, tag, 0, __ATOMIC_ACQUIRE, __ATOMIC_RELAXED)) return;
        if (!(cur & WAITERS) && !__atomic_compare_exchange_n(m, &cur, cur | WAITERS, 0, __ATOMIC_RELAXED, __ATOMIC_RELAXED))
            continue;
        struct regs g = {{cur & ~WAITERS, (u32)m, tag}};
        SVC(0x1A, &g);
        arbitrate_locks++;
        arbitrate_result |= g.r[0];
        if ((*m & ~WAITERS) == tag) return;
    }
}

static void unlock(volatile u32 *m, u32 tag) {
    u32 cur = tag;
    if (__atomic_compare_exchange_n(m, &cur, 0, 0, __ATOMIC_RELEASE, __ATOMIC_RELAXED)) return;
    struct regs g = {{(u32)m}};
    SVC(0x1B, &g);
    arbitrate_unlocks++;
    arbitrate_result |= g.r[0];
}

static void sleep_ns(u32 ns) {
    struct regs g = {{ns, 0}};
    SVC(0x0B, &g);
}

/* what the two threads share */
static volatile u32 child_handle, mutex, condvar, ready, flag, counter, atomic_counter, child_tls, child_arg;
static volatile u32 event_write, event_read, main_waiting;

#define ROUNDS 2000

static void child(u32 arg) {
    child_arg = arg;
    child_tls = tpidruro();
    /* the main thread holds the mutex now: this waits in ArbitrateLock until it lets go */
    lock(&mutex, child_handle);
    counter = counter + 1;
    unlock(&mutex, child_handle);
    for (int i = 0; i < ROUNDS; i++) {
        lock(&mutex, child_handle);
        counter = counter + 1;
        unlock(&mutex, child_handle);
        __atomic_fetch_add(&atomic_counter, 1, __ATOMIC_SEQ_CST);
    }
    sleep_ns(1000000);
    /* the address the main thread waits on */
    flag = 1;
    struct regs s = {{(u32)&flag, 0, 0, 1}};
    SVC(0x35, &s);
    /* the condition variable: once the main thread waits on it (it set main_waiting holding the mutex, which the
       wait gives up), take the mutex, set ready and signal */
    while (!main_waiting) sleep_ns(100000);
    lock(&mutex, child_handle);
    ready = 1;
    struct regs c = {{(u32)&condvar, 1}};
    SVC(0x1D, &c);
    unlock(&mutex, child_handle);
    /* the event */
    struct regs e = {{event_write}};
    SVC(0x11, &e);
    struct regs x = {{0}};
    SVC(0x0A, &x);
}

/* the image's end (the linker's), so the build knows how much bss to give it */
extern char _end[];
u32 fixture_image_end(void) {
    return (u32)_end;
}

/* the fixture's DT_INIT (a raw image has no dynamic table: the runner takes `_init`), run by callback B */
static volatile u32 init_ran;
void _init(void) {
    init_ran = 0x1717;
}

void nninitStartup(void) {
    say("nninitStartup (fixture)");
}

void nnMain(void) {
    say("nnMain (fixture)");
}

/* the fixture's Start: what the boot enters */
u32 _ZN2nn4init5StartEjjPFvvES2_(u32 main_handle, u32 zero, void (*a)(void), void (*b)(void)) {
    u32 r;
    say("fixture: nn::init::Start");
    check("start-arguments", main_handle != 0 && zero == 0, zero);
    a();
    check("init-not-yet", init_ran == 0, init_ran);
    b();
    check("callback-b-ran-dt-init", init_ran == 0x1717, init_ran);

    /* GetInfo */
    check("info-heap-base", get_info(4, CUR_PROCESS, 0, &r) == 0x80000000u && r == 0, r);
    check("info-heap-size", get_info(5, CUR_PROCESS, 0, &r) == 0x7FE00000u, (u32)get_info(5, CUR_PROCESS, 0, &r));
    check("info-alias-none", get_info(3, CUR_PROCESS, 0, &r) == 0, r);
    check("info-space", get_info(12, CUR_PROCESS, 0, &r) == 0x200000u && get_info(13, CUR_PROCESS, 0, &r) == 0xFFC00000u,
          (u32)get_info(13, CUR_PROCESS, 0, &r));
    check("info-stack", get_info(14, CUR_PROCESS, 0, &r) == 0x40000000u, (u32)get_info(14, CUR_PROCESS, 0, &r));
    u64 e0 = get_info(11, 0, 0, &r), e1 = get_info(11, 0, 1, &r);
    check("info-entropy", e0 != e1 && (e0 >> 32) != 0, (u32)(e0 >> 32));
    u64 total = get_info(6, CUR_PROCESS, 0, &r), used = get_info(7, CUR_PROCESS, 0, &r);
    check("info-memory", total > used && total - used <= 0x7FE00000u, (u32)(total - used));

    /* SetHeapSize and the heap's first touch */
    struct regs h = {{0, 0x400000}};
    SVC(0x01, &h);
    check("set-heap-size", h.r[0] == 0 && h.r[1] == 0x80000000u, h.r[0] ? h.r[0] : h.r[1]);
    volatile u32 *heap = (volatile u32 *)h.r[1];
    heap[0] = 0x12345678;
    heap[0x3FFFFC / 4] = 0x9ABCDEF0;
    check("heap-memory", heap[0] == 0x12345678 && heap[0x3FFFFC / 4] == 0x9ABCDEF0, heap[0]);

    /* QueryMemory: the heap, then this code */
    u32 info[10];
    struct regs q = {{(u32)info, 0, 0x80001000u}};
    SVC(0x06, &q);
    check("query-heap", q.r[0] == 0 && info[0] == 0x80000000u && info[1] == 0 && info[2] == 0x400000 && info[4] == 5 && info[6] == 3,
          info[4] << 16 | info[2] >> 12);
    struct regs qc = {{(u32)info, 0, (u32)&check}};
    SVC(0x06, &qc);
    check("query-code", qc.r[0] == 0 && (info[4] == 3 || info[4] == 4) && info[0] <= (u32)&check && info[0] + info[2] > (u32)&check, info[4]);

    /* TPIDRURO: the thread's TLS page in the kernel region */
    u32 tls = tpidruro();
    check("tls", tls >= 0x7C000000u && tls < 0x7E000000u && (tls & 0x1FF) == 0, tls);

    /* the counter: MRRC CNTPCT and GetSystemTick move forward together */
    u64 c0 = cntpct();
    struct regs t = {{0}};
    SVC(0x1E, &t);
    u64 tick = t.r[0] | (u64)t.r[1] << 32;
    u64 c1 = cntpct();
    check("counter", c1 > c0 && tick >= c0 && tick <= c1, (u32)(c1 - c0));

    /* the thread SVCs */
    struct regs gp = {{0, 0xFFFF8000u}};
    SVC(0x0C, &gp);
    check("get-priority", gp.r[0] == 0 && gp.r[1] == 44, gp.r[1]);
    struct regs gi = {{0, 0xFFFF8000u}};
    SVC(0x25, &gi);
    check("get-thread-id", gi.r[0] == 0 && gi.r[1] != 0, gi.r[1]);
    struct regs ev = {{0}};
    SVC(0x45, &ev);
    check("create-event", ev.r[0] == 0 && ev.r[1] != 0 && ev.r[2] != 0, ev.r[0]);
    event_write = ev.r[1];
    event_read = ev.r[2];
    struct regs ct = {{44, (u32)&child, 0xC0FFEE, 0x80000000u + 0x200000, 0}};
    SVC(0x08, &ct);
    check("create-thread", ct.r[0] == 0 && ct.r[1] != 0, ct.r[0]);
    child_handle = ct.r[1];
    /* hold the mutex while the child starts: it waits in ArbitrateLock, the unlock hands it over */
    lock(&mutex, main_handle);
    struct regs st = {{child_handle}};
    SVC(0x09, &st);
    check("start-thread", st.r[0] == 0, st.r[0]);
    sleep_ns(20000000);
    unlock(&mutex, main_handle);
    for (int i = 0; i < ROUNDS; i++) {
        lock(&mutex, main_handle);
        counter = counter + 1;
        unlock(&mutex, main_handle);
        __atomic_fetch_add(&atomic_counter, 1, __ATOMIC_SEQ_CST);
    }

    /* WaitForAddress: wait while flag is 0, until the child signals it */
    u32 waited = 0;
    while (flag == 0) {
        struct regs w = {{(u32)&flag, 2, 0, 0xFFFFFFFFu, 0xFFFFFFFFu}};
        SVC(0x34, &w);
        waited = w.r[0];
        if (w.r[0] != 0 && w.r[0] != 0xFA01) break;
    }
    check("wait-for-address", flag == 1 && (waited == 0 || waited == 0xFA01), waited);
    /* a timeout: nothing signals this word */
    static volatile u32 never;
    struct regs wt = {{(u32)&never, 2, 0, 1000000, 0}};
    SVC(0x34, &wt);
    check("wait-for-address-timeout", wt.r[0] == 0xEA01, wt.r[0]);

    /* the condition variable */
    lock(&mutex, main_handle);
    main_waiting = 1;
    u32 waits = 0, wait_result = 0;
    while (!ready) {
        struct regs cv = {{(u32)&mutex, (u32)&condvar, main_handle, 0xFFFFFFFFu, 0xFFFFFFFFu}};
        SVC(0x1C, &cv);
        waits++;
        wait_result |= cv.r[0];
    }
    check("condition-variable-owner", (mutex & ~WAITERS) == main_handle, mutex);
    unlock(&mutex, main_handle);
    check("condition-variable", ready == 1 && waits >= 1 && wait_result == 0, waits << 16 | wait_result);

    /* the event, then the thread's end */
    u32 handles[1] = {event_read};
    struct regs ws = {{0xFFFFFFFFu, (u32)handles, 1, 0xFFFFFFFFu}};
    SVC(0x18, &ws);
    check("wait-event", ws.r[0] == 0 && ws.r[1] == 0, ws.r[0]);
    struct regs cl = {{event_read}};
    SVC(0x12, &cl);
    handles[0] = child_handle;
    struct regs wc = {{0xFFFFFFFFu, (u32)handles, 1, 0xFFFFFFFFu}};
    SVC(0x18, &wc);
    check("wait-thread-exit", wc.r[0] == 0 && wc.r[1] == 0, wc.r[0]);
    struct regs ch = {{child_handle}};
    SVC(0x16, &ch);
    check("close-handle", ch.r[0] == 0, ch.r[0]);

    check("child-argument", child_arg == 0xC0FFEE, child_arg);
    check("child-tls", child_tls != tls && child_tls >= 0x7C000000u && child_tls < 0x7E000000u, child_tls);
    check("mutex-counter", counter == 2 * ROUNDS + 1, counter);
    check("arbitrate-lock-unlock", arbitrate_locks >= 1 && arbitrate_unlocks >= 1 && arbitrate_result == 0,
          arbitrate_locks << 16 | arbitrate_unlocks);
    check("atomic-counter", atomic_counter == 2 * ROUNDS, atomic_counter);
    host_functions();

    /* the boot's last steps, reached through pointers as an SDK reaches them from another module */
    void (*volatile startup)(void) = nninitStartup;
    void (*volatile app)(void) = nnMain;
    startup();
    app();
    say(failures ? "fixture: FAILED" : "fixture: all checks passed");
    return failures;
}
