/* the A32 side of the contract for 32-bit Switch programs (ARMv8-A AArch32), on top of recomp.h
   code generated for Target::Switch32 includes it after recomp.h, whose Context, Host and macros it keeps as they are
   recomp.h is the 3DS's and doesn't change for this (A32-W2) */

#ifndef SWITCH32_H
#define SWITCH32_H

#include "recomp.h"

/* what the runtime fills for the Switch32 code on top of recomp.h's Host (W5-W6) */
typedef struct Switch32Host {
    /* a Horizon svc, number from the instruction, r15 the addr after it, like recomp.h's svc:
       a host w/ more to do first sets exit (EXIT_UNWIND), one that runs it in its own loop sets EXIT_SVC
       the code goes on after it otherwise, reloading every reg
       arguments come in ctx->r[0..7] and results go back there, as 32-bit Horizon lays them out
       (u64 in a pair, low word first; AARCH32-PLAN §2.4):
         0x01 SetHeapSize            size r1                         -> result r0, base r1
         0x04/0x05 Map/UnmapMemory   dst r0, src r1, size r2         -> result r0
         0x06 QueryMemory            info out r0, addr r2            -> result r0, page info r1
         0x08 CreateThread           entry r1, arg r2, stack r3, priority r0, core r4 -> result r0, handle r1
         0x0B SleepThread            ns r0:r1
         0x0C GetThreadPriority      handle r1                       -> result r0, priority r1
         0x0D SetThreadPriority      handle r0, priority r1          -> result r0
         0x0E GetThreadCoreMask      handle r2                       -> result r0, core r1, mask r2:r3
         0x0F SetThreadCoreMask      handle r0, core r1, mask r2:r3  -> result r0
         0x15 CreateTransferMemory   base r1, size r2, perm r3       -> result r0, handle r1
         0x16 CloseHandle            handle r0                       -> result r0
         0x18 WaitSynchronization    handles r1, count r2, timeout r0:r3 -> result r0, index r1
         0x1A ArbitrateLock          owner r0, tag r1, requester r2  -> result r0
         0x1B ArbitrateUnlock        tag r0                          -> result r0
         0x1C WaitProcessWideKeyAtomic key r0, tag r1, handle r2, timeout r3:r4 -> result r0
         0x1D SignalProcessWideKey   key r0, count r1
         0x1E GetSystemTick          -> r0:r1
         0x25 GetThreadId            handle r1                       -> result r0, id r1:r2
         0x26 Break                  reason r0, info r1, size r2
         0x27 OutputDebugString      string r0, length r1
         0x29 GetInfo                type r1, handle r2, sub-id r0:r3 -> result r0, value r1:r2
         0x34 WaitForAddress         addr r0, type r1, value r2, timeout r3:r4 -> result r0
         0x35 SignalToAddress        addr r0, type r1, value r2, count r3 -> result r0
         0x45 CreateEvent            -> result r0, write handle r1, read handle r2
         0x5F FlushProcessDataCache  process r0, addr r2:r3, size r1:r4 -> result r0
         the rest of 0x09-0x12, 0x17, 0x19 as in 64-bit Horizon, w/ 32-bit pointers
       no 3DS svc numbers or fast paths here: 0x14, 0x25 and 0x28 are UnmapSharedMemory, GetThreadId and
       ReturnFromException */
    void (*svc)(Context *ctx, uint32_t number);
    /* the system counter at 19.2 MHz, what MRRC p15 c14 reads (CNTPCT, and CNTVCT, Horizon leaving CNTVOFF 0)
       reads no guest reg, so the code calls it w/o syncing */
    uint64_t (*counter)(Context *ctx);
    /* an instr that is Undefined here (UDF, a coprocessor the Switch doesn't have, a CP15 access EL0 can't make)
       r15 is its addr and the context is complete; the code stops after it whatever the host does,
       so the host raises the guest's undefined instruction exception or ends the thread */
    void (*undefined)(Context *ctx, uint32_t address, uint32_t opcode);
} Switch32Host;

/* a Switch32 thread's context: recomp.h's Context first, so generated code is handed &s->ctx and finds the rest
   the VFP bank ctx->vfp points at is 64 words, d0-d31 (s0-s31 are d0-d15), fpscr apart as recomp.h has it
   TPIDRURO is recomp.h's tls (the thread's TLS page, the SDK reads its ThreadType at +0x1FC) */
typedef struct Switch32 {
    Context ctx;
    /* TPIDRURW, the reg EL0 may write, per context */
    uint32_t tpidrurw;
    uint32_t reserved;
    /* what the last load exclusive read, a store exclusive only goes thru while memory still holds it */
    uint64_t exclusive_value;
    const Switch32Host *host;
} Switch32;

#define S32(c) ((Switch32 *)(c))

/* the generic timer's frequency, what MRC p15 CNTFRQ reads */
#define S32_CNTFRQ 19200000u

/* VFP words past s31 (d16-d31), always in the context, never in a func's locals */
#define S32_VFP(c) ((c)->vfp)

/* d16-d31 as doubles, and set w/ the result flushed as fpscr asks (the caller passes fpscr) */
static ALWAYS_INLINE double s32_vfp_d(Context *ctx, int d) {
    return vfp_from_d(S32_VFP(ctx)[2 * d], S32_VFP(ctx)[2 * d + 1]);
}

static ALWAYS_INLINE void s32_vfp_set_d(Context *ctx, int d, uint32_t fpscr, double value) {
    uint64_t bits = vfp_to_d_in(fpscr, value);
    S32_VFP(ctx)[2 * d] = (uint32_t)bits;
    S32_VFP(ctx)[2 * d + 1] = (uint32_t)(bits >> 32);
}

/* an svc the host runs right there (see Switch32Host's svc) */
#define SVC32(next, number) do { \
    SYNC_OUT(); \
    ctx->r[15] = (next); \
    S32(ctx)->host->svc(ctx, (number)); \
    if (UNLIKELY(ctx->exit)) return RECOMP_STOPPED; \
    SYNC_IN(); \
} while (0)

/* an Undefined instr: the context completed, the host told, and the code stops */
#define UNDEFINED32(address, opcode) do { \
    SYNC_OUT(); \
    ctx->r[15] = (address); \
    S32(ctx)->host->undefined(ctx, (address), (opcode)); \
    if (!ctx->exit) ctx->exit = EXIT_UNWIND; \
    return RECOMP_STOPPED; \
} while (0)

static ALWAYS_INLINE uint64_t s32_counter(Context *ctx) {
    return S32(ctx)->host->counter(ctx);
}

/* dmb, dsb, isb and their CP15 forms: other host threads see guest memory in program order across them */
#define S32_FENCE() __atomic_thread_fence(__ATOMIC_SEQ_CST)

/* lda and stl in each size, ordered against every other one (RCsc) and the fences: on a directly reachable page
   an atomic access, else the host's w/ a fence */
#define S32_ORDERED(bits) \
static ALWAYS_INLINE uint##bits##_t s32_load_acquire##bits(Context *ctx, uint32_t address) { \
    uint8_t *at = mem_span_in(ctx->read_pages, address, (bits) / 8); \
    if (LIKELY(at)) return __atomic_load_n((uint##bits##_t *)at, __ATOMIC_SEQ_CST); \
    uint##bits##_t value = (uint##bits##_t)mem_read##bits(ctx, address); \
    S32_FENCE(); \
    return value; \
} \
static ALWAYS_INLINE void s32_store_release##bits(Context *ctx, uint32_t address, uint##bits##_t value) { \
    uint8_t *at = mem_span_in(ctx->write_pages, address, (bits) / 8); \
    if (LIKELY(at)) { __atomic_store_n((uint##bits##_t *)at, value, __ATOMIC_SEQ_CST); return; } \
    S32_FENCE(); \
    mem_write##bits(ctx, address, value); \
    S32_FENCE(); \
}
S32_ORDERED(8)
S32_ORDERED(16)
S32_ORDERED(32)

/* ldrex and ldaex in each size: the monitor gets the addr and the value read (acquire 1 orders it like lda) */
static ALWAYS_INLINE uint64_t s32_load_exclusive(Context *ctx, uint32_t address, int bytes, int acquire) {
    uint64_t value;
    switch (bytes) {
    case 1: value = mem_read8(ctx, address); break;
    case 2: value = mem_read16(ctx, address); break;
    case 4: value = mem_read32(ctx, address); break;
    default: {
        const uint8_t *at = mem_read_span(ctx, address, 8);
        if (LIKELY(at)) value = __atomic_load_n((const uint64_t *)at, __ATOMIC_RELAXED);
        else value = mem_read32(ctx, address) | (uint64_t)mem_read32(ctx, address + 4) << 32;
    }
    }
    if (acquire) S32_FENCE();
    ctx->exclusive = 1;
    ctx->exclusive_address = address;
    S32(ctx)->exclusive_value = value;
    return value;
}

/* strex and stlex in each size, 0 when the store went thru: only at the monitor's addr, and only while memory still
   holds what the load exclusive read (a compare and swap, so another host thread's store in between fails it)
   the monitor is open again after any of them */
static ALWAYS_INLINE uint32_t s32_store_exclusive(Context *ctx, uint32_t address, int bytes, uint64_t value) {
    uint64_t expected = S32(ctx)->exclusive_value;
    if (!ctx->exclusive || ctx->exclusive_address != address) {
        ctx->exclusive = 0;
        return 1;
    }
    ctx->exclusive = 0;
    uint8_t *at = mem_span_in(ctx->write_pages, address, (uint32_t)bytes);
    if (LIKELY(at)) {
        switch (bytes) {
        case 1: { uint8_t old = (uint8_t)expected; return !__atomic_compare_exchange_n(at, &old, (uint8_t)value, 0, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED); }
        case 2: { uint16_t old = (uint16_t)expected; return !__atomic_compare_exchange_n((uint16_t *)at, &old, (uint16_t)value, 0, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED); }
        case 4: { uint32_t old = (uint32_t)expected; return !__atomic_compare_exchange_n((uint32_t *)at, &old, (uint32_t)value, 0, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED); }
        default: return !__atomic_compare_exchange_n((uint64_t *)at, &expected, value, 0, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED);
        }
    }
    /* a page the host handles: no other thread can be in the middle of it w/o the host knowing */
    S32_FENCE();
    switch (bytes) {
    case 1: if (mem_read8(ctx, address) != (uint8_t)expected) return 1; mem_write8(ctx, address, (uint8_t)value); break;
    case 2: if (mem_read16(ctx, address) != (uint16_t)expected) return 1; mem_write16(ctx, address, (uint16_t)value); break;
    case 4: if (mem_read32(ctx, address) != (uint32_t)expected) return 1; mem_write32(ctx, address, (uint32_t)value); break;
    default:
        if ((mem_read32(ctx, address) | (uint64_t)mem_read32(ctx, address + 4) << 32) != expected) return 1;
        mem_write32(ctx, address, (uint32_t)value);
        mem_write32(ctx, address + 4, (uint32_t)(value >> 32));
    }
    S32_FENCE();
    return 0;
}

/* sdiv and udiv: dividing by zero gives 0 (no trap in the A profile), INT_MIN / -1 gives INT_MIN */
static ALWAYS_INLINE uint32_t s32_sdiv(uint32_t n, uint32_t m) {
    if (UNLIKELY(m == 0)) return 0;
    if (UNLIKELY(n == 0x80000000u && m == 0xFFFFFFFFu)) return n;
    return (uint32_t)((int32_t)n / (int32_t)m);
}

static ALWAYS_INLINE uint32_t s32_udiv(uint32_t n, uint32_t m) {
    return LIKELY(m != 0) ? n / m : 0;
}

/* crc32 and crc32c of the low bytes of value: reflected, no inversion, poly 0xEDB88320 or 0x82F63B78 */
static inline uint32_t s32_crc32(uint32_t crc, uint32_t value, int bytes, uint32_t poly) {
    crc ^= bytes == 4 ? value : value & ((1u << (8 * bytes)) - 1);
    for (int i = 0; i < 8 * bytes; i++) crc = (crc >> 1) ^ (poly & (0u - (crc & 1)));
    return crc;
}

/* the FP-ARMv8 and VFPv3 roundings: mode 0 to nearest, ties even; 1 toward +inf; 2 toward -inf; 3 toward zero;
   4 to nearest, ties away (VCVTA, VRINTA); the result keeps the value's sign (-0.3 rounds to -0) */
static inline double s32_round(double value, int mode) {
    double rounded;
    switch (mode) {
    case 0: {
        double low = floor(value), fraction = value - low;
        rounded = fraction > 0.5 ? low + 1.0 : fraction < 0.5 ? low : fmod(low, 2.0) == 0.0 ? low : low + 1.0;
        break;
    }
    case 1: rounded = ceil(value); break;
    case 2: rounded = floor(value); break;
    case 3: rounded = trunc(value); break;
    default: rounded = round(value);
    }
    return copysign(rounded, value);
}

/* fpscr's RMode as a mode above */
static ALWAYS_INLINE int s32_fpscr_mode(uint32_t fpscr) {
    return (int)((fpscr >> 22) & 3);
}

/* to a 32-bit int in a mode, saturating, NaN to 0 */
static inline uint32_t s32_to_int(double value, int mode, int is_signed) {
    if (value != value) return 0;
    double rounded = s32_round(value, mode);
    return is_signed ? vfp_to_s32(rounded) : vfp_to_u32(rounded);
}

/* to fixed point w/ frac fraction bits in a size-bit int (16 or 32), toward zero and saturating, as the 32 bits
   the register gets (a 16-bit result sign or zero extended) */
static inline uint32_t s32_to_fixed(double value, int frac, int size, int is_unsigned) {
    if (value != value) return 0;
    double scaled = trunc(ldexp(value, frac));
    if (is_unsigned) {
        double top = size == 16 ? 65535.0 : 4294967295.0;
        return scaled <= 0.0 ? 0 : scaled >= top ? (uint32_t)top : (uint32_t)scaled;
    }
    double top = size == 16 ? 32767.0 : 2147483647.0;
    if (scaled >= top) return (uint32_t)(int32_t)top;
    if (scaled <= -top - 1.0) return (uint32_t)(int32_t)(-top - 1.0);
    return (uint32_t)(int32_t)scaled;
}

/* from a size-bit fixed point value (the register's low bits) w/ frac fraction bits, exact as a double */
static inline double s32_from_fixed(uint32_t bits, int frac, int size, int is_unsigned) {
    double value;
    if (size == 16) value = is_unsigned ? (double)(uint16_t)bits : (double)(int16_t)bits;
    else value = is_unsigned ? (double)bits : (double)(int32_t)bits;
    return ldexp(value, -frac);
}

/* vmaxnm and vminnm: a quiet NaN loses to a number, a signalling one wins (quieted, the first of two), two NaNs give
   the first quieted, +0 is bigger than -0 */
static inline double s32_maxnm(double a, double b, int min) {
    uint64_t x, y;
    memcpy(&x, &a, 8);
    memcpy(&y, &b, 8);
    int xnan = a != a, ynan = b != b;
    int xs = xnan && !(x & 0x0008000000000000ull), ys = ynan && !(y & 0x0008000000000000ull);
    if (xs || ys || (xnan && ynan)) {
        uint64_t q = ((xs || (!ys && xnan)) ? x : y) | 0x0008000000000000ull;
        double r;
        memcpy(&r, &q, 8);
        return r;
    }
    if (xnan) return b;
    if (ynan) return a;
    if (a == b) return (signbit(a) != 0) == (min != 0) ? a : b;
    return (a < b) == (min != 0) ? a : b;
}

/* the same for singles, on their bits: widening a signalling NaN to a double would quiet it */
static inline uint32_t s32_maxnm_s(uint32_t a, uint32_t b, int min) {
    int xnan = (a & 0x7F800000u) == 0x7F800000u && (a & 0x007FFFFFu), ynan = (b & 0x7F800000u) == 0x7F800000u && (b & 0x007FFFFFu);
    int xs = xnan && !(a & 0x00400000u), ys = ynan && !(b & 0x00400000u);
    if (xs || ys || (xnan && ynan)) return ((xs || (!ys && xnan)) ? a : b) | 0x00400000u;
    if (xnan) return b;
    if (ynan) return a;
    float r = (float)s32_maxnm((double)vfp_from_s(a), (double)vfp_from_s(b), min);
    uint32_t bits;
    memcpy(&bits, &r, 4);
    return bits;
}

/* ---- Advanced SIMD (NEON) and the crypto extension (A32-W4) ----
   a D reg is a uint64_t, lane 0 in the low bits; a Q reg is two of them (lo the even D). Lanes are e bits (8, 16,
   32 or 64), e always a constant in the generated code so the loops unroll. A saturating op sets *qc, which the
   code ORs into FPSCR.QC (bit 27). NEON floating point runs on the standard FPSCR value whatever FPSCR holds:
   denormal inputs and results flushed to zero (keeping the sign), any NaN result the default NaN, to nearest */

#define S32N_QC 0x08000000u

typedef struct S32Q { uint64_t lo, hi; } S32Q;

static ALWAYS_INLINE uint64_t s32n_mask(int e) { return e >= 64 ? ~0ull : (1ull << e) - 1; }
static ALWAYS_INLINE uint64_t s32n_lane(uint64_t v, int e, int i) { return e >= 64 ? v : (v >> ((i * e) & 63)) & s32n_mask(e); }
/* a lane's value as an integer, signed or not */
static ALWAYS_INLINE __int128 s32n_wide(uint64_t x, int e, int u) {
    if (u) return (__int128)(x & s32n_mask(e));
    return e >= 64 ? (__int128)(int64_t)x : (__int128)((int64_t)(x << (64 - e)) >> (64 - e));
}
/* ORs lane i (e bits) into r, which starts at 0 */
#define S32N_SET(r, e, i, x) ((r) |= ((uint64_t)(x) & s32n_mask(e)) << (((i) * (e)) & 63))

static ALWAYS_INLINE uint64_t s32n_sat(__int128 v, int e, int u, uint32_t *qc) {
    __int128 hi = u ? (__int128)s32n_mask(e) : (__int128)(s32n_mask(e) >> 1);
    __int128 lo = u ? 0 : -hi - 1;
    if (v > hi) { *qc = 1; return (uint64_t)hi; }
    if (v < lo) { *qc = 1; return (uint64_t)lo; }
    return (uint64_t)v;
}

static ALWAYS_INLINE uint64_t s32n_dup(int e, uint64_t x) {
    uint64_t r = 0;
    for (int i = 0; i < 64 / e; i++) S32N_SET(r, e, i, x);
    return r;
}

/* carry-less product of the low bits of x and y, kept to 64 bits */
static ALWAYS_INLINE uint64_t s32n_clmul(uint64_t x, uint64_t y, int bits) {
    uint64_t r = 0;
    for (int i = 0; i < bits; i++) if ((y >> i) & 1) r ^= x << i;
    return r;
}

/* a shift by a signed amount (VSHL/VQSHL/VRSHL/VQRSHL by reg): left when positive, right when negative */
static ALWAYS_INLINE uint64_t s32n_shift_by(int e, int u, int sat, int round, uint64_t x, int shift, uint32_t *qc) {
    __int128 v = s32n_wide(x, e, u);
    if (shift >= 0) {
        if (!sat) return shift >= e ? 0 : x << shift;
        if (v == 0) return 0;
        if (shift >= e) return s32n_sat(v < 0 ? -((__int128)1 << 100) : ((__int128)1 << 100), e, u, qc);
        return s32n_sat(v * ((__int128)1 << shift), e, u, qc);
    }
    int n = -shift;
    if (round) {
        if (n > e + 1) n = e + 1;
        return (uint64_t)((v + ((__int128)1 << (n - 1))) >> n);
    }
    if (n > e) n = e;
    return (uint64_t)(v >> n);
}

enum {
    S32N_ADD, S32N_SUB, S32N_HADD, S32N_RHADD, S32N_HSUB, S32N_QADD, S32N_QSUB, S32N_CGT, S32N_CGE, S32N_CEQ,
    S32N_TST, S32N_MAX, S32N_MIN, S32N_ABD, S32N_MUL, S32N_PMUL, S32N_SHL, S32N_QSHL, S32N_RSHL, S32N_QRSHL,
    S32N_QDMULH, S32N_QRDMULH, S32N_QDMUL
};

/* the integer ops lane by lane, u: the lanes unsigned */
static ALWAYS_INLINE uint64_t s32n_int(int op, int e, int u, uint64_t a, uint64_t b, uint32_t *qc) {
    uint64_t r = 0;
    for (int i = 0; i < 64 / e; i++) {
        uint64_t x = s32n_lane(a, e, i), y = s32n_lane(b, e, i), v;
        __int128 sx = s32n_wide(x, e, u), sy = s32n_wide(y, e, u);
        switch (op) {
        case S32N_ADD: v = x + y; break;
        case S32N_SUB: v = x - y; break;
        case S32N_HADD: v = (uint64_t)((sx + sy) >> 1); break;
        case S32N_RHADD: v = (uint64_t)((sx + sy + 1) >> 1); break;
        case S32N_HSUB: v = (uint64_t)((sx - sy) >> 1); break;
        case S32N_QADD: v = s32n_sat(sx + sy, e, u, qc); break;
        case S32N_QSUB: v = s32n_sat(sx - sy, e, u, qc); break;
        case S32N_CGT: v = sx > sy ? ~0ull : 0; break;
        case S32N_CGE: v = sx >= sy ? ~0ull : 0; break;
        case S32N_CEQ: v = x == y ? ~0ull : 0; break;
        case S32N_TST: v = (x & y) ? ~0ull : 0; break;
        case S32N_MAX: v = sx > sy ? x : y; break;
        case S32N_MIN: v = sx < sy ? x : y; break;
        case S32N_ABD: v = (uint64_t)(sx > sy ? sx - sy : sy - sx); break;
        case S32N_MUL: v = x * y; break;
        case S32N_PMUL: v = s32n_clmul(x, y, e); break;
        case S32N_SHL: v = s32n_shift_by(e, u, 0, 0, x, (int8_t)y, qc); break;
        case S32N_QSHL: v = s32n_shift_by(e, u, 1, 0, x, (int8_t)y, qc); break;
        case S32N_RSHL: v = s32n_shift_by(e, u, 0, 1, x, (int8_t)y, qc); break;
        case S32N_QRSHL: v = s32n_shift_by(e, u, 1, 1, x, (int8_t)y, qc); break;
        case S32N_QDMULH: v = s32n_sat((2 * sx * sy) >> e, e, 0, qc); break;
        case S32N_QRDMULH: v = s32n_sat((2 * sx * sy + ((__int128)1 << (e - 1))) >> e, e, 0, qc); break;
        default: v = s32n_sat(2 * sx * sy, e, 0, qc); break; /* S32N_QDMUL, the doubling of a widened product */
        }
        S32N_SET(r, e, i, v);
    }
    return r;
}

/* VPADD, VPMAX, VPMIN on D regs: a's pairs then b's */
static ALWAYS_INLINE uint64_t s32n_pairwise(int op, int e, int u, uint64_t a, uint64_t b) {
    int n = 64 / e;
    uint64_t r = 0;
    for (int i = 0; i < n; i++) {
        uint64_t src = i < n / 2 ? a : b;
        int j = (i % (n / 2)) * 2;
        uint64_t x = s32n_lane(src, e, j), y = s32n_lane(src, e, j + 1), v;
        __int128 sx = s32n_wide(x, e, u), sy = s32n_wide(y, e, u);
        v = op == S32N_ADD ? x + y : op == S32N_MAX ? (sx > sy ? x : y) : (sx < sy ? x : y);
        S32N_SET(r, e, i, v);
    }
    return r;
}

/* half (0 or 1) of v's e-bit lanes widened to 2e bits, the D of a Q result */
static ALWAYS_INLINE uint64_t s32n_widen(int e, int u, uint64_t v, int half) {
    int n = 32 / e;
    uint64_t r = 0;
    for (int i = 0; i < n; i++) S32N_SET(r, 2 * e, i, (uint64_t)s32n_wide(s32n_lane(v, e, half * n + i), e, u));
    return r;
}

/* VPADDL: each pair of e-bit lanes added into a 2e-bit lane */
static ALWAYS_INLINE uint64_t s32n_paddl(int e, int u, uint64_t v) {
    uint64_t r = 0;
    for (int i = 0; i < 32 / e; i++)
        S32N_SET(r, 2 * e, i, (uint64_t)(s32n_wide(s32n_lane(v, e, 2 * i), e, u) + s32n_wide(s32n_lane(v, e, 2 * i + 1), e, u)));
    return r;
}

enum { S32N_NARROW, S32N_NARROW_HIGH, S32N_NARROW_HIGH_ROUND, S32N_NARROW_SS, S32N_NARROW_UU, S32N_NARROW_SU };

/* a Q's (lo, hi) 2e-bit lanes narrowed to e bits: the low halves, the high halves (rounded), or saturated */
static ALWAYS_INLINE uint64_t s32n_narrow(int kind, int e, uint64_t lo, uint64_t hi, uint32_t *qc) {
    int n = 32 / e;
    uint64_t r = 0;
    for (int i = 0; i < 2 * n; i++) {
        uint64_t x = s32n_lane(i < n ? lo : hi, 2 * e, i % n), v;
        switch (kind) {
        case S32N_NARROW: v = x; break;
        case S32N_NARROW_HIGH: v = x >> e; break;
        case S32N_NARROW_HIGH_ROUND: v = ((x + (1ull << (e - 1))) & s32n_mask(2 * e)) >> e; break;
        case S32N_NARROW_SS: v = s32n_sat(s32n_wide(x, 2 * e, 0), e, 0, qc); break;
        case S32N_NARROW_UU: v = s32n_sat(s32n_wide(x, 2 * e, 1), e, 1, qc); break;
        default: v = s32n_sat(s32n_wide(x, 2 * e, 0), e, 1, qc); break;
        }
        S32N_SET(r, e, i, v);
    }
    return r;
}

/* VSHRN, VRSHRN, VQ(R)SHRN, VQ(R)SHRUN: a Q's 2e-bit lanes shifted right (rounded), then narrowed to e bits */
static ALWAYS_INLINE uint64_t s32n_shift_narrow(int e, int src_u, int sat, int dst_u, int round, int shift, uint64_t lo,
                                                uint64_t hi, uint32_t *qc) {
    int n = 32 / e;
    uint64_t r = 0;
    for (int i = 0; i < 2 * n; i++) {
        __int128 x = s32n_wide(s32n_lane(i < n ? lo : hi, 2 * e, i % n), 2 * e, src_u);
        if (round) x += (__int128)1 << (shift - 1);
        x >>= shift;
        S32N_SET(r, e, i, sat ? s32n_sat(x, e, dst_u, qc) : (uint64_t)x);
    }
    return r;
}

enum { S32N_SHR, S32N_RSHR, S32N_SHLI, S32N_QSHLI, S32N_QSHLU, S32N_SRI, S32N_SLI };

/* the shifts by an immediate lane by lane (d, the old dest, for VSRI and VSLI) */
static ALWAYS_INLINE uint64_t s32n_shift(int op, int e, int u, int shift, uint64_t x, uint64_t d, uint32_t *qc) {
    uint64_t r = 0;
    for (int i = 0; i < 64 / e; i++) {
        uint64_t l = s32n_lane(x, e, i), old = s32n_lane(d, e, i), v, m;
        __int128 w = s32n_wide(l, e, u);
        switch (op) {
        case S32N_SHR: v = (uint64_t)(w >> shift); break;
        case S32N_RSHR: v = (uint64_t)((w + ((__int128)1 << (shift - 1))) >> shift); break;
        case S32N_SHLI: v = l << shift; break;
        case S32N_QSHLI: v = s32n_sat(w * ((__int128)1 << shift), e, u, qc); break;
        case S32N_QSHLU: v = s32n_sat(s32n_wide(l, e, 0) * ((__int128)1 << shift), e, 1, qc); break;
        case S32N_SRI:
            m = shift >= e ? 0 : s32n_mask(e) >> shift;
            v = (old & ~m) | ((shift >= e ? 0 : l >> shift) & m);
            break;
        default: /* S32N_SLI */
            m = (s32n_mask(e) << shift) & s32n_mask(e);
            v = (old & ~m) | ((l << shift) & m);
            break;
        }
        S32N_SET(r, e, i, v);
    }
    return r;
}

enum { S32N_CLS, S32N_CLZ, S32N_CNT, S32N_ABS, S32N_NEG, S32N_QABS, S32N_QNEG, S32N_CGT0, S32N_CGE0, S32N_CEQ0, S32N_CLE0, S32N_CLT0 };

static ALWAYS_INLINE uint64_t s32n_unary(int op, int e, uint64_t a, uint32_t *qc) {
    uint64_t r = 0;
    for (int i = 0; i < 64 / e; i++) {
        uint64_t x = s32n_lane(a, e, i), v, y;
        __int128 s = s32n_wide(x, e, 0);
        switch (op) {
        case S32N_CLS:
            y = ((x >> 1) ^ x) & s32n_mask(e - 1);
            v = y ? (uint64_t)(__builtin_clzll(y) - (64 - (e - 1))) : (uint64_t)(e - 1);
            break;
        case S32N_CLZ: v = x ? (uint64_t)(__builtin_clzll(x) - (64 - e)) : (uint64_t)e; break;
        case S32N_CNT: v = (uint64_t)__builtin_popcountll(x); break;
        case S32N_ABS: v = (uint64_t)(s < 0 ? -s : s); break;
        case S32N_NEG: v = (uint64_t)(-s); break;
        case S32N_QABS: v = s32n_sat(s < 0 ? -s : s, e, 0, qc); break;
        case S32N_QNEG: v = s32n_sat(-s, e, 0, qc); break;
        case S32N_CGT0: v = s > 0 ? ~0ull : 0; break;
        case S32N_CGE0: v = s >= 0 ? ~0ull : 0; break;
        case S32N_CEQ0: v = s == 0 ? ~0ull : 0; break;
        case S32N_CLE0: v = s <= 0 ? ~0ull : 0; break;
        default: v = s < 0 ? ~0ull : 0; break; /* S32N_CLT0 */
        }
        S32N_SET(r, e, i, v);
    }
    return r;
}

/* VREV16/32/64: the e-bit lanes reversed in each group of bits */
static ALWAYS_INLINE uint64_t s32n_rev(int group, int e, uint64_t x) {
    uint64_t r = 0;
    int per = group / e;
    for (int i = 0; i < 64 / e; i++) S32N_SET(r, e, (i / per) * per + (per - 1 - i % per), s32n_lane(x, e, i));
    return r;
}

enum { S32N_ZIP, S32N_UZP, S32N_TRN };

/* VZIP, VUZP and VTRN of d (d0, d1) and m (m0, m1), D regs (q 0, d0 and m0) or Q regs: which D of the result,
   d's then m's (0-1 for D, 0-3 for Q) */
static ALWAYS_INLINE uint64_t s32n_permute(int kind, int e, int q, uint64_t d0, uint64_t d1, uint64_t m0, uint64_t m1, int which) {
    int per = 64 / e, n = q ? 2 * per : per, parts = q ? 2 : 1;
    uint64_t in[4] = {d0, d1, m0, m1}, r = 0;
    int target = which / parts, part = which % parts;
#define S32N_PLANE(o, k) s32n_lane(in[(o) * 2 + (k) / per], e, (k) % per)
    for (int i = 0; i < per; i++) {
        int k = part * per + i, g = target * n + k;
        uint64_t v;
        if (kind == S32N_ZIP) {
            v = S32N_PLANE(g & 1, g >> 1);
        } else if (kind == S32N_UZP) {
            int j = g < n ? 2 * g : 2 * (g - n) + 1;
            v = S32N_PLANE(j / n, j % n);
        } else if (target == 0) {
            v = (k & 1) ? S32N_PLANE(1, k - 1) : S32N_PLANE(0, k);
        } else {
            v = (k & 1) ? S32N_PLANE(1, k) : S32N_PLANE(0, k + 1);
        }
        S32N_SET(r, e, i, v);
    }
#undef S32N_PLANE
    return r;
}

/* VEXT of Q regs: the bytes from imm of n (low) then m, which D of the result */
static ALWAYS_INLINE uint64_t s32n_ext_q(int imm, uint64_t n0, uint64_t n1, uint64_t m0, uint64_t m1, int which) {
    uint64_t in[4] = {n0, n1, m0, m1}, r = 0;
    for (int i = 0; i < 8; i++) {
        int b = imm + which * 8 + i;
        r |= ((in[b / 8] >> (8 * (b % 8))) & 0xFF) << (8 * i);
    }
    return r;
}

/* VTBL and VTBX: bytes of the regs-long table t0.. picked by index's bytes, out of range 0 (VTBL) or d's (VTBX) */
static ALWAYS_INLINE uint64_t s32n_tbl(int regs, int tbx, uint64_t t0, uint64_t t1, uint64_t t2, uint64_t t3, uint64_t index, uint64_t d) {
    uint64_t t[4] = {t0, t1, t2, t3}, r = 0;
    for (int i = 0; i < 8; i++) {
        unsigned x = (unsigned)(index >> (8 * i)) & 0xFF;
        uint64_t v = x < 8u * (unsigned)regs ? (t[x / 8] >> (8 * (x % 8))) & 0xFF : tbx ? (d >> (8 * i)) & 0xFF : 0;
        r |= v << (8 * i);
    }
    return r;
}

/* the standard FPSCR value's floating point: inputs and results flushed, NaN results the default NaN */
static ALWAYS_INLINE float s32n_fin(uint32_t bits) {
    if (!(bits & 0x7F800000u)) bits &= 0x80000000u;
    return vfp_from_s(bits);
}

static ALWAYS_INLINE int s32n_isnan(uint32_t bits) { return (bits & 0x7F800000u) == 0x7F800000u && (bits & 0x007FFFFFu); }

static ALWAYS_INLINE uint32_t s32n_fout(float value) {
    uint32_t bits;
    memcpy(&bits, &value, 4);
    if (s32n_isnan(bits)) return 0x7FC00000u;
    if (!(bits & 0x7F800000u)) bits &= 0x80000000u;
    return bits;
}

/* FPMax and FPMin (min 1) on bits: NaN gives the default NaN, +0 beats -0 */
static ALWAYS_INLINE uint32_t s32n_fmax(uint32_t a, uint32_t b, int min) {
    if (!(a & 0x7F800000u)) a &= 0x80000000u;
    if (!(b & 0x7F800000u)) b &= 0x80000000u;
    if (s32n_isnan(a) || s32n_isnan(b)) return 0x7FC00000u;
    float x = vfp_from_s(a), y = vfp_from_s(b);
    if (x == y) return min ? (a | b) : (a & b);
    return (x > y) != (min != 0) ? a : b;
}

/* FPMaxNum and FPMinNum: a quiet NaN loses to a number, then FPMax (a signalling NaN gives the default NaN) */
static ALWAYS_INLINE uint32_t s32n_fmaxnm(uint32_t a, uint32_t b, int min) {
    int qa = s32n_isnan(a) && (a & 0x00400000u), qb = s32n_isnan(b) && (b & 0x00400000u);
    if (qa && !s32n_isnan(b)) a = min ? 0x7F800000u : 0xFF800000u;
    else if (qb && !s32n_isnan(a)) b = min ? 0x7F800000u : 0xFF800000u;
    return s32n_fmax(a, b, min);
}

enum {
    S32N_FADD, S32N_FSUB, S32N_FMUL, S32N_FMLA, S32N_FMLS, S32N_FFMA, S32N_FFMS, S32N_FABD, S32N_FMAX, S32N_FMIN,
    S32N_FMAXNM, S32N_FMINNM, S32N_FCEQ, S32N_FCGE, S32N_FCGT, S32N_FACGE, S32N_FACGT, S32N_FRECPS, S32N_FRSQRTS,
    S32N_FCLE, S32N_FCLT
};

static ALWAYS_INLINE uint32_t s32n_f32(int op, uint32_t a, uint32_t b, uint32_t d) {
    float x = s32n_fin(a), y = s32n_fin(b);
    int nan = s32n_isnan(a) || s32n_isnan(b);
    switch (op) {
    case S32N_FADD: return s32n_fout(x + y);
    case S32N_FSUB: return s32n_fout(x - y);
    case S32N_FMUL: return s32n_fout(x * y);
    case S32N_FMLA: return s32n_fout(s32n_fin(d) + s32n_fin(s32n_fout(x * y)));
    case S32N_FMLS: return s32n_fout(s32n_fin(d) - s32n_fin(s32n_fout(x * y)));
    case S32N_FFMA: return s32n_fout(fmaf(x, y, s32n_fin(d)));
    case S32N_FFMS: return s32n_fout(fmaf(-x, y, s32n_fin(d)));
    case S32N_FABD: return s32n_fout(x - y) & 0x7FFFFFFFu;
    case S32N_FMAX: return s32n_fmax(a, b, 0);
    case S32N_FMIN: return s32n_fmax(a, b, 1);
    case S32N_FMAXNM: return s32n_fmaxnm(a, b, 0);
    case S32N_FMINNM: return s32n_fmaxnm(a, b, 1);
    case S32N_FCEQ: return !nan && x == y ? ~0u : 0;
    case S32N_FCGE: return !nan && x >= y ? ~0u : 0;
    case S32N_FCGT: return !nan && x > y ? ~0u : 0;
    case S32N_FCLE: return !nan && x <= y ? ~0u : 0;
    case S32N_FCLT: return !nan && x < y ? ~0u : 0;
    case S32N_FACGE: return !nan && fabsf(x) >= fabsf(y) ? ~0u : 0;
    case S32N_FACGT: return !nan && fabsf(x) > fabsf(y) ? ~0u : 0;
    case S32N_FRECPS:
        if (nan) return 0x7FC00000u;
        if ((isinf(x) && y == 0.0f) || (x == 0.0f && isinf(y))) return 0x40000000u;
        return s32n_fout(fmaf(-x, y, 2.0f));
    default: /* S32N_FRSQRTS */
        if (nan) return 0x7FC00000u;
        if ((isinf(x) && y == 0.0f) || (x == 0.0f && isinf(y))) return 0x3FC00000u;
        /* (3 - x*y) / 2 in double: as floats 3 - x*y can overflow where its half doesn't (the oracle found it) */
        return s32n_fout((float)(fma(-(double)x, (double)y, 3.0) * 0.5));
    }
}

/* a float op on both lanes of D regs */
static ALWAYS_INLINE uint64_t s32n_float(int op, uint64_t a, uint64_t b, uint64_t d) {
    return s32n_f32(op, (uint32_t)a, (uint32_t)b, (uint32_t)d) | (uint64_t)s32n_f32(op, (uint32_t)(a >> 32), (uint32_t)(b >> 32), (uint32_t)(d >> 32)) << 32;
}

/* VPADD, VPMAX, VPMIN .F32: a's pair then b's */
static ALWAYS_INLINE uint64_t s32n_float_pairwise(int op, uint64_t a, uint64_t b) {
    return s32n_f32(op, (uint32_t)a, (uint32_t)(a >> 32), 0) | (uint64_t)s32n_f32(op, (uint32_t)b, (uint32_t)(b >> 32), 0) << 32;
}

/* ARM's reciprocal and reciprocal square root estimates, 9 bits in, 9 bits out (RecipEstimate, RecipSqrtEstimate) */
static inline uint32_t s32n_recip_estimate(uint32_t a) {
    a = a * 2 + 1;
    uint32_t b = (1u << 19) / a;
    return (b + 1) / 2;
}

static inline uint32_t s32n_rsqrt_estimate(uint32_t a) {
    if (a < 256) a = a * 2 + 1;
    else a = ((a >> 1) << 1) * 2 + 2;
    /* the largest b w/ a * (b + 1)^2 < 2^28 (b from 512) */
    uint64_t b = (uint64_t)sqrt((double)(1u << 28) / (double)a);
    while (b > 512 && (uint64_t)a * b * b >= (1ull << 28)) b--;
    if (b < 512) b = 512;
    while ((uint64_t)a * (b + 1) * (b + 1) < (1ull << 28)) b++;
    return (uint32_t)((b + 1) / 2);
}

enum { S32N_FRECPE, S32N_FRSQRTE, S32N_URECPE, S32N_URSQRTE, S32N_FTOS, S32N_FTOU, S32N_STOF, S32N_UTOF };

/* the one-operand float ops and conversions of a lane, frac the fixed-point fraction bits (0 for ints) */
static inline uint32_t s32n_f32_unary(int op, uint32_t a, int frac) {
    switch (op) {
    case S32N_FRECPE: {
        if (!(a & 0x7F800000u)) a &= 0x80000000u;
        uint32_t sign = a & 0x80000000u, exp = (a >> 23) & 0xFF;
        if (s32n_isnan(a)) return 0x7FC00000u;
        if (exp == 0xFF) return sign;
        if (exp == 0) return sign | 0x7F800000u;
        if (exp >= 253) return sign;
        uint32_t estimate = s32n_recip_estimate(256 | ((a >> 15) & 0xFF));
        return sign | (253 - exp) << 23 | (estimate & 0xFF) << 15;
    }
    case S32N_FRSQRTE: {
        if (!(a & 0x7F800000u)) a &= 0x80000000u;
        uint32_t exp = (a >> 23) & 0xFF;
        if (s32n_isnan(a)) return 0x7FC00000u;
        if (exp == 0) return (a & 0x80000000u) | 0x7F800000u;
        if (a & 0x80000000u) return 0x7FC00000u;
        if (exp == 0xFF) return 0;
        uint32_t scaled = (exp & 1) ? 128 | ((a >> 16) & 0x7F) : 256 | ((a >> 15) & 0xFF);
        uint32_t estimate = s32n_rsqrt_estimate(scaled);
        return ((380 - exp) / 2) << 23 | (estimate & 0xFF) << 15;
    }
    case S32N_URECPE:
        if (!(a & 0x80000000u)) return 0xFFFFFFFFu;
        return s32n_recip_estimate(a >> 23) << 23;
    case S32N_URSQRTE:
        if (!(a >> 30)) return 0xFFFFFFFFu;
        /* bits 31:23 (256-511) when bit 31 is set, else bits 30:23 (128-255): both a >> 23 */
        return s32n_rsqrt_estimate(a >> 23) << 23;
    case S32N_FTOS:
    case S32N_FTOU: {
        if (s32n_isnan(a)) return 0;
        double v = trunc(ldexp((double)s32n_fin(a), frac));
        if (op == S32N_FTOS) return v >= 2147483647.0 ? 0x7FFFFFFFu : v <= -2147483648.0 ? 0x80000000u : (uint32_t)(int32_t)v;
        return v >= 4294967295.0 ? 0xFFFFFFFFu : v <= 0.0 ? 0 : (uint32_t)v;
    }
    case S32N_STOF: return s32n_fout((float)ldexp((double)(int32_t)a, -frac));
    default: return s32n_fout((float)ldexp((double)a, -frac)); /* S32N_UTOF */
    }
}

static ALWAYS_INLINE uint64_t s32n_float_unary(int op, uint64_t a, int frac) {
    return s32n_f32_unary(op, (uint32_t)a, frac) | (uint64_t)s32n_f32_unary(op, (uint32_t)(a >> 32), frac) << 32;
}

/* VRINT{N,X,A,Z,M,P} and VCVT{A,N,P,M} .F32 lanes, mode as s32_round's (no flags kept) */
static inline uint32_t s32n_f32_round(uint32_t a, int mode, int to_int, int is_signed) {
    if (!(a & 0x7F800000u)) a &= 0x80000000u;
    if (to_int) return s32_to_int((double)vfp_from_s(a), mode, is_signed);
    if (s32n_isnan(a)) return 0x7FC00000u;
    if ((a & 0x7F800000u) == 0x7F800000u) return a;
    float r = (float)s32_round((double)vfp_from_s(a), mode);
    uint32_t bits;
    memcpy(&bits, &r, 4);
    return bits;
}

static ALWAYS_INLINE uint64_t s32n_float_round(uint64_t a, int mode, int to_int, int is_signed) {
    return s32n_f32_round((uint32_t)a, mode, to_int, is_signed) | (uint64_t)s32n_f32_round((uint32_t)(a >> 32), mode, to_int, is_signed) << 32;
}

/* the crypto extension on Q regs (lo, hi): AES rounds, SHA-1 and SHA-256 */
static inline uint8_t s32n_gf_mul(uint8_t a, uint8_t b) {
    uint8_t r = 0;
    for (int i = 0; i < 8; i++) {
        if (b & 1) r ^= a;
        a = (uint8_t)((a << 1) ^ ((a & 0x80) ? 0x1B : 0));
        b >>= 1;
    }
    return r;
}

static inline uint8_t s32n_gf_inverse(uint8_t x) {
    uint8_t r = 1, p = x;
    /* x^254 */
    for (int e = 254; e; e >>= 1) {
        if (e & 1) r = s32n_gf_mul(r, p);
        p = s32n_gf_mul(p, p);
    }
    return x ? r : 0;
}

static ALWAYS_INLINE uint8_t s32n_rotl8(uint8_t x, int n) { return (uint8_t)((x << n) | (x >> (8 - n))); }

static inline uint8_t s32n_sbox(uint8_t x) {
    uint8_t b = s32n_gf_inverse(x);
    return b ^ s32n_rotl8(b, 1) ^ s32n_rotl8(b, 2) ^ s32n_rotl8(b, 3) ^ s32n_rotl8(b, 4) ^ 0x63;
}

static inline uint8_t s32n_inv_sbox(uint8_t y) {
    return s32n_gf_inverse(s32n_rotl8(y, 1) ^ s32n_rotl8(y, 3) ^ s32n_rotl8(y, 6) ^ 0x05);
}

static inline void s32n_bytes(S32Q q, uint8_t *b) {
    for (int i = 0; i < 8; i++) { b[i] = (uint8_t)(q.lo >> (8 * i)); b[8 + i] = (uint8_t)(q.hi >> (8 * i)); }
}

static inline S32Q s32n_from_bytes(const uint8_t *b) {
    S32Q q = {0, 0};
    for (int i = 0; i < 8; i++) { q.lo |= (uint64_t)b[i] << (8 * i); q.hi |= (uint64_t)b[8 + i] << (8 * i); }
    return q;
}

enum { S32N_AESE, S32N_AESD, S32N_AESMC, S32N_AESIMC };

/* AESE: SubBytes(ShiftRows(d ^ m)); AESD: the inverses; AESMC/AESIMC: (Inv)MixColumns(m); bytes column-major */
static inline S32Q s32n_aes(int op, uint64_t d0, uint64_t d1, uint64_t m0, uint64_t m1) {
    uint8_t in[16], out[16];
    S32Q x = {m0, m1};
    if (op <= S32N_AESD) { x.lo ^= d0; x.hi ^= d1; }
    s32n_bytes(x, in);
    for (int c = 0; c < 4; c++) {
        for (int r = 0; r < 4; r++) {
            const uint8_t *col = in + 4 * c;
            switch (op) {
            case S32N_AESE: out[r + 4 * c] = s32n_sbox(in[r + 4 * ((c + r) % 4)]); break;
            case S32N_AESD: out[r + 4 * c] = s32n_inv_sbox(in[r + 4 * ((c + 4 - r) % 4)]); break;
            case S32N_AESMC:
                out[r + 4 * c] = s32n_gf_mul(col[r], 2) ^ s32n_gf_mul(col[(r + 1) % 4], 3) ^ col[(r + 2) % 4] ^ col[(r + 3) % 4];
                break;
            default:
                out[r + 4 * c] = s32n_gf_mul(col[r], 14) ^ s32n_gf_mul(col[(r + 1) % 4], 11) ^ s32n_gf_mul(col[(r + 2) % 4], 13) ^ s32n_gf_mul(col[(r + 3) % 4], 9);
                break;
            }
        }
    }
    return s32n_from_bytes(out);
}

static ALWAYS_INLINE uint32_t s32n_rol(uint32_t x, int n) { return (x << n) | (x >> ((32 - n) & 31)); }
static ALWAYS_INLINE uint32_t s32n_ror(uint32_t x, int n) { return (x >> n) | (x << ((32 - n) & 31)); }

static inline void s32n_words(uint64_t lo, uint64_t hi, uint32_t *w) {
    w[0] = (uint32_t)lo; w[1] = (uint32_t)(lo >> 32); w[2] = (uint32_t)hi; w[3] = (uint32_t)(hi >> 32);
}

static inline S32Q s32n_from_words(const uint32_t *w) {
    S32Q q = {w[0] | (uint64_t)w[1] << 32, w[2] | (uint64_t)w[3] << 32};
    return q;
}

enum { S32N_SHA1C, S32N_SHA1P, S32N_SHA1M, S32N_SHA1SU0, S32N_SHA256H, S32N_SHA256H2, S32N_SHA256SU1, S32N_SHA1H, S32N_SHA1SU1, S32N_SHA256SU0 };

/* the SHA ops: d the hash or schedule (Qd), n (Qn, or Sn's word for SHA1C/P/M), m (Qm) */
static inline S32Q s32n_sha(int op, uint64_t d0, uint64_t d1, uint64_t n0, uint64_t n1, uint64_t m0, uint64_t m1) {
    uint32_t x[4], y[4], w[4], r[4];
    s32n_words(d0, d1, x);
    s32n_words(n0, n1, y);
    s32n_words(m0, m1, w);
    switch (op) {
    case S32N_SHA1C:
    case S32N_SHA1P:
    case S32N_SHA1M: {
        uint32_t e = y[0];
        for (int i = 0; i < 4; i++) {
            uint32_t t = op == S32N_SHA1C ? (((x[2] ^ x[3]) & x[1]) ^ x[3])
                       : op == S32N_SHA1P ? (x[1] ^ x[2] ^ x[3])
                       : ((x[1] & x[2]) | ((x[1] | x[2]) & x[3]));
            e = e + s32n_rol(x[0], 5) + t + w[i];
            x[1] = s32n_rol(x[1], 30);
            uint32_t top = x[3];
            x[3] = x[2]; x[2] = x[1]; x[1] = x[0]; x[0] = e;
            e = top;
        }
        return s32n_from_words(x);
    }
    case S32N_SHA1SU0:
        r[0] = x[2] ^ x[0] ^ w[0]; r[1] = x[3] ^ x[1] ^ w[1]; r[2] = y[0] ^ x[2] ^ w[2]; r[3] = y[1] ^ x[3] ^ w[3];
        return s32n_from_words(r);
    case S32N_SHA1H:
        r[0] = s32n_rol(w[0], 30); r[1] = r[2] = r[3] = 0;
        return s32n_from_words(r);
    case S32N_SHA1SU1: {
        uint32_t t[4] = {x[0] ^ w[1], x[1] ^ w[2], x[2] ^ w[3], x[3]};
        r[0] = s32n_rol(t[0], 1); r[1] = s32n_rol(t[1], 1); r[2] = s32n_rol(t[2], 1);
        r[3] = s32n_rol(t[3], 1) ^ s32n_rol(t[0], 2);
        return s32n_from_words(r);
    }
    case S32N_SHA256H:
    case S32N_SHA256H2: {
        /* SHA256H: hash(X = d, Y = n), keeps X; SHA256H2: hash(X = n, Y = d), keeps Y */
        uint32_t a[4], b[4];
        for (int i = 0; i < 4; i++) { a[i] = op == S32N_SHA256H ? x[i] : y[i]; b[i] = op == S32N_SHA256H ? y[i] : x[i]; }
        for (int i = 0; i < 4; i++) {
            uint32_t chs = ((b[1] ^ b[2]) & b[0]) ^ b[2];
            uint32_t maj = (a[0] & a[1]) | ((a[0] | a[1]) & a[2]);
            uint32_t t = b[3] + (s32n_ror(b[0], 6) ^ s32n_ror(b[0], 11) ^ s32n_ror(b[0], 25)) + chs + w[i];
            a[3] = t + a[3];
            b[3] = t + (s32n_ror(a[0], 2) ^ s32n_ror(a[0], 13) ^ s32n_ror(a[0], 22)) + maj;
            uint32_t a3 = a[3], b3 = b[3];
            a[3] = a[2]; a[2] = a[1]; a[1] = a[0]; a[0] = b3;
            b[3] = b[2]; b[2] = b[1]; b[1] = b[0]; b[0] = a3;
        }
        return s32n_from_words(op == S32N_SHA256H ? a : b);
    }
    case S32N_SHA256SU0: {
        uint32_t t[4] = {x[1], x[2], x[3], w[0]};
        for (int i = 0; i < 4; i++) r[i] = (s32n_ror(t[i], 7) ^ s32n_ror(t[i], 18) ^ (t[i] >> 3)) + x[i];
        return s32n_from_words(r);
    }
    default: { /* S32N_SHA256SU1 */
        uint32_t t0[4] = {y[1], y[2], y[3], w[0]};
        for (int i = 0; i < 2; i++) {
            uint32_t elt = w[2 + i];
            r[i] = (s32n_ror(elt, 17) ^ s32n_ror(elt, 19) ^ (elt >> 10)) + x[i] + t0[i];
        }
        for (int i = 2; i < 4; i++) {
            uint32_t elt = r[i - 2];
            r[i] = (s32n_ror(elt, 17) ^ s32n_ror(elt, 19) ^ (elt >> 10)) + x[i] + t0[i];
        }
        return s32n_from_words(r);
    }
    }
}

/* VMULL.P64: the 128-bit carry-less product */
static inline S32Q s32n_pmull64(uint64_t a, uint64_t b) {
    S32Q r = {0, 0};
    for (int i = 0; i < 64; i++) {
        if ((b >> i) & 1) {
            r.lo ^= a << i;
            if (i) r.hi ^= a >> (64 - i);
        }
    }
    return r;
}

#endif
