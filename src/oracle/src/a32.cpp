// nx-oracle32's dynarmic side (A32-W2): dynarmic's A32 JIT (ARMv8, accurate settings) stepped over one case's
// instruction words from a given state, on its own copy of the data window. CP15 is what Horizon gives EL0:
// TPIDRURW (read/write), TPIDRURO (read), CNTFRQ, the counter (MRRC c14, opc1 0 and 1) and the CP15 barriers;
// any other coprocessor access is Undefined, as no coprocessor is configured for it.

#include <cstdint>
#include <cstring>
#include <memory>
#include <optional>

#include "dynarmic/interface/A32/a32.h"
#include "dynarmic/interface/A32/config.h"
#include "dynarmic/interface/A32/coprocessor.h"
#include "dynarmic/interface/exclusive_monitor.h"

using namespace Dynarmic;
using u8 = std::uint8_t;
using u16 = std::uint16_t;
using u32 = std::uint32_t;
using u64 = std::uint64_t;

// the state both sides start from and end with (a32.rs `State`)
struct State {
    u32 r[16];
    u32 ext[64];
    u32 cpsr;
    u32 fpscr;
    u32 tpidrurw;
    u32 tpidruro;
    u32 svc;
    u32 svcs;
    u32 undefined;
    u32 other;
};

constexpr u32 DATA = 0x10000, DATA_SIZE = 0x10000;
constexpr u32 CODE = 0x00100000, CODE_SIZE = 0x40000;
constexpr u64 COUNTER = 0x1122334455667788ull;

struct Env final : A32::UserCallbacks {
    u8 *data = nullptr;
    const u8 *code = nullptr;
    State *st = nullptr;
    A32::Jit *jit = nullptr;
    u64 ticks = 0;
    bool off_window = false;

    u8 *at(u32 a, u32 n) {
        if (a >= DATA && a + n <= DATA + DATA_SIZE) return data + (a - DATA);
        off_window = true;
        return nullptr;
    }
    template <class T> T read(u32 a) {
        T v = 0;
        if (u8 *p = at(a, sizeof v)) std::memcpy(&v, p, sizeof v);
        return v;
    }
    template <class T> void write(u32 a, T v) {
        if (u8 *p = at(a, sizeof v)) std::memcpy(p, &v, sizeof v);
    }
    template <class T> bool exclusive(u32 a, T v, T expected) {
        if (read<T>(a) != expected) return false;
        write(a, v);
        return true;
    }

    std::optional<u32> MemoryReadCode(u32 a) override {
        if (a < CODE || a + 4 > CODE + CODE_SIZE) return std::nullopt;
        u32 v;
        std::memcpy(&v, code + (a - CODE), 4);
        return v;
    }
    u8 MemoryRead8(u32 a) override { return read<u8>(a); }
    u16 MemoryRead16(u32 a) override { return read<u16>(a); }
    u32 MemoryRead32(u32 a) override { return read<u32>(a); }
    u64 MemoryRead64(u32 a) override { return read<u64>(a); }
    void MemoryWrite8(u32 a, u8 v) override { write(a, v); }
    void MemoryWrite16(u32 a, u16 v) override { write(a, v); }
    void MemoryWrite32(u32 a, u32 v) override { write(a, v); }
    void MemoryWrite64(u32 a, u64 v) override { write(a, v); }
    bool MemoryWriteExclusive8(u32 a, u8 v, u8 e) override { return exclusive(a, v, e); }
    bool MemoryWriteExclusive16(u32 a, u16 v, u16 e) override { return exclusive(a, v, e); }
    bool MemoryWriteExclusive32(u32 a, u32 v, u32 e) override { return exclusive(a, v, e); }
    bool MemoryWriteExclusive64(u32 a, u64 v, u64 e) override { return exclusive(a, v, e); }
    void InterpreterFallback(u32, size_t) override {
        st->other = 0x100;
        jit->HaltExecution();
    }
    void CallSVC(u32 swi) override {
        st->svc = swi;
        st->svcs++;
    }
    void ExceptionRaised(u32, A32::Exception e) override {
        if (e == A32::Exception::UndefinedInstruction) st->undefined++;
        else st->other = static_cast<u32>(e) + 1;
        jit->HaltExecution();
    }
    void AddTicks(u64 t) override { ticks = t >= ticks ? 0 : ticks - t; }
    u64 GetTicksRemaining() override { return ticks; }
};

struct Cp15 final : A32::Coprocessor {
    u32 tpidrurw = 0, tpidruro = 0, cntfrq = 19200000u;

    static u64 counter(void *, u32, u32) { return COUNTER; }
    static u64 fence(void *, u32, u32) { return 0; }

    std::optional<Callback> CompileInternalOperation(bool, unsigned, A32::CoprocReg, A32::CoprocReg, A32::CoprocReg,
                                                     unsigned) override {
        return std::nullopt;
    }
    CallbackOrAccessOneWord CompileSendOneWord(bool two, unsigned opc1, A32::CoprocReg n, A32::CoprocReg m,
                                               unsigned opc2) override {
        using R = A32::CoprocReg;
        if (two || opc1 != 0) return std::monostate{};
        if (n == R::C13 && m == R::C0 && opc2 == 2) return &tpidrurw;
        if (n == R::C7 && ((m == R::C10 && (opc2 == 4 || opc2 == 5)) || (m == R::C5 && opc2 == 4)))
            return Callback{&fence, std::nullopt};
        return std::monostate{};
    }
    CallbackOrAccessTwoWords CompileSendTwoWords(bool, unsigned, A32::CoprocReg) override { return std::monostate{}; }
    CallbackOrAccessOneWord CompileGetOneWord(bool two, unsigned opc1, A32::CoprocReg n, A32::CoprocReg m,
                                              unsigned opc2) override {
        using R = A32::CoprocReg;
        if (two || opc1 != 0 || m != R::C0) return std::monostate{};
        if (n == R::C13 && opc2 == 2) return &tpidrurw;
        if (n == R::C13 && opc2 == 3) return &tpidruro;
        if (n == R::C14 && opc2 == 0) return &cntfrq;
        return std::monostate{};
    }
    CallbackOrAccessTwoWords CompileGetTwoWords(bool two, unsigned opc, A32::CoprocReg m) override {
        if (!two && opc <= 1 && m == A32::CoprocReg::C14) return Callback{&counter, std::nullopt};
        return std::monostate{};
    }
    std::optional<Callback> CompileLoadWords(bool, bool, A32::CoprocReg, std::optional<u8>) override { return std::nullopt; }
    std::optional<Callback> CompileStoreWords(bool, bool, A32::CoprocReg, std::optional<u8>) override { return std::nullopt; }
};

struct Oracle {
    Env env;
    std::shared_ptr<Cp15> cp15 = std::make_shared<Cp15>();
    ExclusiveMonitor monitor{1};
    std::unique_ptr<A32::Jit> jit;
};

extern "C" void *a32_new(u8 *data, const u8 *code) {
    auto *o = new Oracle;
    o->env.data = data;
    o->env.code = code;
    A32::UserConfig config;
    config.callbacks = &o->env;
    config.arch_version = A32::ArchVersion::v8;
    config.coprocessors[15] = o->cp15;
    config.global_monitor = &o->monitor;
    o->jit = std::make_unique<A32::Jit>(config);
    o->env.jit = o->jit.get();
    return o;
}

// runs `steps` instrs from pc and state st (updated in place); 0, or -1 when an access left the data window
extern "C" int a32_run(void *handle, State *st, u32 pc, u32 steps) {
    auto *o = static_cast<Oracle *>(handle);
    auto &jit = *o->jit;
    for (int i = 0; i < 16; i++) jit.Regs()[i] = st->r[i];
    jit.Regs()[15] = pc;
    for (int i = 0; i < 64; i++) jit.ExtRegs()[i] = st->ext[i];
    jit.SetCpsr(st->cpsr);
    jit.SetFpscr(st->fpscr);
    jit.ClearExclusiveState();
    o->monitor.Clear();
    jit.ClearHalt();
    o->cp15->tpidrurw = st->tpidrurw;
    o->cp15->tpidruro = st->tpidruro;
    o->env.st = st;
    o->env.off_window = false;
    for (u32 i = 0; i < steps && !st->undefined && !st->other; i++) {
        o->env.ticks = 1;
        jit.Step();
    }
    for (int i = 0; i < 16; i++) st->r[i] = jit.Regs()[i];
    for (int i = 0; i < 64; i++) st->ext[i] = jit.ExtRegs()[i];
    st->cpsr = jit.Cpsr();
    st->fpscr = jit.Fpscr();
    st->tpidrurw = o->cp15->tpidrurw;
    return o->env.off_window ? -1 : 0;
}
