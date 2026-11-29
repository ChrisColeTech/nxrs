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

#endif
