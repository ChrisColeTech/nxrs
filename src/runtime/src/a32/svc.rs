//! The 32-bit SVC ABI in front of the 64-bit handlers (AARCH32-PLAN §2.4, switch32.h's svc hook): a 32-bit
//! Horizon SVC takes its arguments in r0-r7 and gives its results there, with a u64 in a register pair (low word
//! first). Each row maps the registers in to the x registers the 64-bit handler reads (the runtime's `rt_svc` path,
//! and so the os layer's handlers once it is installed) and the x registers it writes back out. A number with no
//! row is unknown: the caller stops on it.

/// An argument: one register, or a pair (low, high) as one u64.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reg {
    W(u8),
    P(u8, u8),
}

use Reg::{P, W};

pub struct Row {
    pub number: u32,
    pub name: &'static str,
    /// x register <- 32-bit register(s)
    pub ins: &'static [(u8, Reg)],
    /// x register -> 32-bit register(s) (a W gets the low 32 bits)
    pub outs: &'static [(u8, Reg)],
}

const R0: &[(u8, Reg)] = &[(0, W(0))];
const R0_R1: &[(u8, Reg)] = &[(0, W(0)), (1, W(1))];
/// result r0, a u64 value r1:r2
const R0_P12: &[(u8, Reg)] = &[(0, W(0)), (1, P(1, 2))];

/// Every 32-bit SVC this host answers, by number.
pub const ROWS: &[Row] = &[
    Row { number: 0x01, name: "SetHeapSize", ins: &[(1, W(1))], outs: R0_R1 },
    Row { number: 0x02, name: "SetMemoryPermission", ins: &[(0, W(0)), (1, W(1)), (2, W(2))], outs: R0 },
    Row { number: 0x03, name: "SetMemoryAttribute", ins: &[(0, W(0)), (1, W(1)), (2, W(2)), (3, W(3))], outs: R0 },
    Row { number: 0x04, name: "MapMemory", ins: &[(0, W(0)), (1, W(1)), (2, W(2))], outs: R0 },
    Row { number: 0x05, name: "UnmapMemory", ins: &[(0, W(0)), (1, W(1)), (2, W(2))], outs: R0 },
    Row { number: 0x06, name: "QueryMemory", ins: &[(0, W(0)), (2, W(2))], outs: R0_R1 },
    Row { number: 0x07, name: "ExitProcess", ins: &[], outs: &[] },
    Row {
        number: 0x08,
        name: "CreateThread",
        ins: &[(1, W(1)), (2, W(2)), (3, W(3)), (4, W(0)), (5, W(4))],
        outs: R0_R1,
    },
    Row { number: 0x09, name: "StartThread", ins: &[(0, W(0))], outs: R0 },
    Row { number: 0x0A, name: "ExitThread", ins: &[], outs: &[] },
    Row { number: 0x0B, name: "SleepThread", ins: &[(0, P(0, 1))], outs: &[] },
    Row { number: 0x0C, name: "GetThreadPriority", ins: &[(1, W(1))], outs: R0_R1 },
    Row { number: 0x0D, name: "SetThreadPriority", ins: &[(0, W(0)), (1, W(1))], outs: R0 },
    Row { number: 0x0E, name: "GetThreadCoreMask", ins: &[(2, W(2))], outs: &[(0, W(0)), (1, W(1)), (2, P(2, 3))] },
    Row { number: 0x0F, name: "SetThreadCoreMask", ins: &[(0, W(0)), (1, W(1)), (2, P(2, 3))], outs: R0 },
    Row { number: 0x10, name: "GetCurrentProcessorNumber", ins: &[], outs: R0 },
    Row { number: 0x11, name: "SignalEvent", ins: &[(0, W(0))], outs: R0 },
    Row { number: 0x12, name: "ClearEvent", ins: &[(0, W(0))], outs: R0 },
    Row { number: 0x13, name: "MapSharedMemory", ins: &[(0, W(0)), (1, W(1)), (2, W(2)), (3, W(3))], outs: R0 },
    Row { number: 0x14, name: "UnmapSharedMemory", ins: &[(0, W(0)), (1, W(1)), (2, W(2))], outs: R0 },
    Row { number: 0x15, name: "CreateTransferMemory", ins: &[(1, W(1)), (2, W(2)), (3, W(3))], outs: R0_R1 },
    Row { number: 0x16, name: "CloseHandle", ins: &[(0, W(0))], outs: R0 },
    Row { number: 0x17, name: "ResetSignal", ins: &[(0, W(0))], outs: R0 },
    Row {
        number: 0x18,
        name: "WaitSynchronization",
        ins: &[(1, W(1)), (2, W(2)), (3, P(0, 3))],
        outs: R0_R1,
    },
    Row { number: 0x19, name: "CancelSynchronization", ins: &[(0, W(0))], outs: R0 },
    Row { number: 0x1A, name: "ArbitrateLock", ins: &[(0, W(0)), (1, W(1)), (2, W(2))], outs: R0 },
    Row { number: 0x1B, name: "ArbitrateUnlock", ins: &[(0, W(0))], outs: R0 },
    Row {
        number: 0x1C,
        name: "WaitProcessWideKeyAtomic",
        ins: &[(0, W(0)), (1, W(1)), (2, W(2)), (3, P(3, 4))],
        outs: R0,
    },
    Row { number: 0x1D, name: "SignalProcessWideKey", ins: &[(0, W(0)), (1, W(1))], outs: R0 },
    Row { number: 0x1E, name: "GetSystemTick", ins: &[], outs: &[(0, P(0, 1))] },
    Row { number: 0x1F, name: "ConnectToNamedPort", ins: &[(1, W(1))], outs: R0_R1 },
    Row { number: 0x21, name: "SendSyncRequest", ins: &[(0, W(0))], outs: R0 },
    Row { number: 0x22, name: "SendSyncRequestWithUserBuffer", ins: &[(0, W(0)), (1, W(1)), (2, W(2))], outs: R0 },
    Row { number: 0x24, name: "GetProcessId", ins: &[(1, W(1))], outs: R0_P12 },
    Row { number: 0x25, name: "GetThreadId", ins: &[(1, W(1))], outs: R0_P12 },
    Row { number: 0x26, name: "Break", ins: &[(0, W(0)), (1, W(1)), (2, W(2))], outs: R0 },
    Row { number: 0x27, name: "OutputDebugString", ins: &[(0, W(0)), (1, W(1))], outs: R0 },
    Row { number: 0x29, name: "GetInfo", ins: &[(1, W(1)), (2, W(2)), (3, P(0, 3))], outs: R0_P12 },
    Row { number: 0x2C, name: "MapPhysicalMemory", ins: &[(0, W(0)), (1, W(1))], outs: R0 },
    Row { number: 0x2D, name: "UnmapPhysicalMemory", ins: &[(0, W(0)), (1, W(1))], outs: R0 },
    Row { number: 0x30, name: "GetResourceLimitLimitValue", ins: &[(1, W(1)), (2, W(2))], outs: R0_P12 },
    Row { number: 0x31, name: "GetResourceLimitCurrentValue", ins: &[(1, W(1)), (2, W(2))], outs: R0_P12 },
    Row { number: 0x32, name: "SetThreadActivity", ins: &[(0, W(0)), (1, W(1))], outs: R0 },
    Row {
        number: 0x34,
        name: "WaitForAddress",
        ins: &[(0, W(0)), (1, W(1)), (2, W(2)), (3, P(3, 4))],
        outs: R0,
    },
    Row {
        number: 0x35,
        name: "SignalToAddress",
        ins: &[(0, W(0)), (1, W(1)), (2, W(2)), (3, W(3))],
        outs: R0,
    },
    Row { number: 0x36, name: "SynchronizePreemptionState", ins: &[], outs: &[] },
    Row { number: 0x37, name: "GetResourceLimitPeakValue", ins: &[(1, W(1)), (2, W(2))], outs: R0_P12 },
    Row { number: 0x45, name: "CreateEvent", ins: &[], outs: &[(0, W(0)), (1, W(1)), (2, W(2))] },
    Row {
        number: 0x5F,
        name: "FlushProcessDataCache",
        ins: &[(0, W(0)), (1, P(2, 3)), (2, P(1, 4))],
        outs: R0,
    },
    Row { number: 0x6F, name: "GetSystemInfo", ins: &[(1, W(1)), (2, W(2)), (3, P(0, 3))], outs: R0_P12 },
];

/// The row of an SVC number.
pub fn row(number: u32) -> Option<&'static Row> {
    ROWS.iter().find(|r| r.number == number)
}

/// The 64-bit argument registers for a row: x0-x7, zero where the row puts nothing.
pub fn inputs(row: &Row, r: &[u32; 16]) -> [u64; 8] {
    let mut x = [0u64; 8];
    for &(xi, reg) in row.ins {
        x[xi as usize] = match reg {
            W(a) => r[a as usize] as u64,
            P(lo, hi) => r[lo as usize] as u64 | (r[hi as usize] as u64) << 32,
        };
    }
    x
}

/// The 64-bit handler's results back into the 32-bit registers.
pub fn outputs(row: &Row, x: &[u64; 8], r: &mut [u32; 16]) {
    for &(xi, reg) in row.outs {
        let v = x[xi as usize];
        match reg {
            W(a) => r[a as usize] = v as u32,
            P(lo, hi) => {
                r[lo as usize] = v as u32;
                r[hi as usize] = (v >> 32) as u32;
            }
        }
    }
}

/// Runs SVC `number` from the 32-bit registers through `handler` (which gets and updates x0-x7): None for a number
/// with no row (nothing is changed then). WaitForAddress's 64-bit compare (type 3) does not exist for a 32-bit
/// process: InvalidEnumValue without the handler.
pub fn dispatch(number: u32, r: &mut [u32; 16], handler: &mut dyn FnMut(&mut [u64; 8])) -> Option<&'static Row> {
    let row = row(number)?;
    let mut x = inputs(row, r);
    if number == 0x34 && x[1] == 3 {
        x[0] = 0xF001;
    } else {
        handler(&mut x);
    }
    outputs(row, &x, r);
    Some(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// r0..r7 = 0x1000_0000 * (i + 1) + i: every register distinct in both halves of a pair
    fn regs() -> [u32; 16] {
        let mut r = [0u32; 16];
        for (i, v) in r.iter_mut().enumerate().take(8) {
            *v = 0x1000_0000 * (i as u32 + 1) + i as u32;
        }
        r
    }

    fn pair(r: &[u32; 16], lo: usize, hi: usize) -> u64 {
        r[lo] as u64 | (r[hi] as u64) << 32
    }

    /// One row: what the 64-bit handler sees (`want_x`, unlisted x zero) and, for results x0..x3 given as
    /// 0xA0+i in the low word and 0xB0+i in the high, the registers that come back (`want_r`, unlisted unchanged).
    fn check(number: u32, want_x: &[(usize, u64)], want_r: &[(usize, u32)]) {
        let row = row(number).unwrap_or_else(|| panic!("svc {number:#x} has a row"));
        let r = regs();
        let x = inputs(row, &r);
        for i in 0..8 {
            let want = want_x.iter().find(|w| w.0 == i).map_or(0, |w| w.1);
            assert_eq!(x[i], want, "{} x{i}", row.name);
        }
        let mut out = [0u64; 8];
        for (i, v) in out.iter_mut().enumerate() {
            *v = (0xB0 + i as u64) << 32 | (0xA0 + i as u64);
        }
        let mut back = r;
        outputs(row, &out, &mut back);
        for i in 0..8 {
            let want = want_r.iter().find(|w| w.0 == i).map_or(r[i], |w| w.1);
            assert_eq!(back[i], want, "{} r{i}", row.name);
        }
    }

    #[test]
    fn memory_rows() {
        let r = regs();
        check(0x01, &[(1, r[1] as u64)], &[(0, 0xA0), (1, 0xA1)]);
        check(0x02, &[(0, r[0] as u64), (1, r[1] as u64), (2, r[2] as u64)], &[(0, 0xA0)]);
        check(0x03, &[(0, r[0] as u64), (1, r[1] as u64), (2, r[2] as u64), (3, r[3] as u64)], &[(0, 0xA0)]);
        check(0x04, &[(0, r[0] as u64), (1, r[1] as u64), (2, r[2] as u64)], &[(0, 0xA0)]);
        check(0x05, &[(0, r[0] as u64), (1, r[1] as u64), (2, r[2] as u64)], &[(0, 0xA0)]);
        check(0x06, &[(0, r[0] as u64), (2, r[2] as u64)], &[(0, 0xA0), (1, 0xA1)]);
        check(0x13, &[(0, r[0] as u64), (1, r[1] as u64), (2, r[2] as u64), (3, r[3] as u64)], &[(0, 0xA0)]);
        check(0x14, &[(0, r[0] as u64), (1, r[1] as u64), (2, r[2] as u64)], &[(0, 0xA0)]);
        check(0x15, &[(1, r[1] as u64), (2, r[2] as u64), (3, r[3] as u64)], &[(0, 0xA0), (1, 0xA1)]);
        check(0x2C, &[(0, r[0] as u64), (1, r[1] as u64)], &[(0, 0xA0)]);
        check(0x2D, &[(0, r[0] as u64), (1, r[1] as u64)], &[(0, 0xA0)]);
        // FlushProcessDataCache(process r0, address r2:r3, size r1:r4) as (w0, x1 address, x2 size)
        check(0x5F, &[(0, r[0] as u64), (1, pair(&r, 2, 3)), (2, pair(&r, 1, 4))], &[(0, 0xA0)]);
    }

    #[test]
    fn thread_rows() {
        let r = regs();
        // CreateThread(entry r1, arg r2, stack r3, priority r0, core r4) as (x1, x2, x3, w4, w5)
        check(
            0x08,
            &[(1, r[1] as u64), (2, r[2] as u64), (3, r[3] as u64), (4, r[0] as u64), (5, r[4] as u64)],
            &[(0, 0xA0), (1, 0xA1)],
        );
        check(0x09, &[(0, r[0] as u64)], &[(0, 0xA0)]);
        check(0x0A, &[], &[]);
        check(0x07, &[], &[]);
        // SleepThread(ns r0:r1): no result register
        check(0x0B, &[(0, pair(&r, 0, 1))], &[]);
        check(0x0C, &[(1, r[1] as u64)], &[(0, 0xA0), (1, 0xA1)]);
        check(0x0D, &[(0, r[0] as u64), (1, r[1] as u64)], &[(0, 0xA0)]);
        // GetThreadCoreMask(handle r2) -> r0, core r1, mask r2:r3
        check(0x0E, &[(2, r[2] as u64)], &[(0, 0xA0), (1, 0xA1), (2, 0xA2), (3, 0xB2)]);
        check(0x0F, &[(0, r[0] as u64), (1, r[1] as u64), (2, pair(&r, 2, 3))], &[(0, 0xA0)]);
        check(0x10, &[], &[(0, 0xA0)]);
        check(0x25, &[(1, r[1] as u64)], &[(0, 0xA0), (1, 0xA1), (2, 0xB1)]);
        check(0x32, &[(0, r[0] as u64), (1, r[1] as u64)], &[(0, 0xA0)]);
        check(0x36, &[], &[]);
    }

    #[test]
    fn synchronization_rows() {
        let r = regs();
        check(0x11, &[(0, r[0] as u64)], &[(0, 0xA0)]);
        check(0x12, &[(0, r[0] as u64)], &[(0, 0xA0)]);
        check(0x16, &[(0, r[0] as u64)], &[(0, 0xA0)]);
        check(0x17, &[(0, r[0] as u64)], &[(0, 0xA0)]);
        // WaitSynchronization(handles r1, count r2, timeout r0:r3) -> r0, index r1
        check(0x18, &[(1, r[1] as u64), (2, r[2] as u64), (3, pair(&r, 0, 3))], &[(0, 0xA0), (1, 0xA1)]);
        check(0x19, &[(0, r[0] as u64)], &[(0, 0xA0)]);
        check(0x1A, &[(0, r[0] as u64), (1, r[1] as u64), (2, r[2] as u64)], &[(0, 0xA0)]);
        check(0x1B, &[(0, r[0] as u64)], &[(0, 0xA0)]);
        // WaitProcessWideKeyAtomic(address r0, key r1, tag r2, timeout r3:r4)
        check(0x1C, &[(0, r[0] as u64), (1, r[1] as u64), (2, r[2] as u64), (3, pair(&r, 3, 4))], &[(0, 0xA0)]);
        check(0x1D, &[(0, r[0] as u64), (1, r[1] as u64)], &[(0, 0xA0)]);
        // WaitForAddress(address r0, type r1, value r2, timeout r3:r4)
        check(0x34, &[(0, r[0] as u64), (1, r[1] as u64), (2, r[2] as u64), (3, pair(&r, 3, 4))], &[(0, 0xA0)]);
        check(0x35, &[(0, r[0] as u64), (1, r[1] as u64), (2, r[2] as u64), (3, r[3] as u64)], &[(0, 0xA0)]);
        check(0x45, &[], &[(0, 0xA0), (1, 0xA1), (2, 0xA2)]);
    }

    #[test]
    fn information_and_ipc_rows() {
        let r = regs();
        check(0x1E, &[], &[(0, 0xA0), (1, 0xB0)]);
        // GetInfo(type r1, handle r2, sub-id r0:r3) -> r0, value r1:r2
        check(0x29, &[(1, r[1] as u64), (2, r[2] as u64), (3, pair(&r, 0, 3))], &[(0, 0xA0), (1, 0xA1), (2, 0xB1)]);
        check(0x6F, &[(1, r[1] as u64), (2, r[2] as u64), (3, pair(&r, 0, 3))], &[(0, 0xA0), (1, 0xA1), (2, 0xB1)]);
        for n in [0x30, 0x31, 0x37] {
            check(n, &[(1, r[1] as u64), (2, r[2] as u64)], &[(0, 0xA0), (1, 0xA1), (2, 0xB1)]);
        }
        check(0x24, &[(1, r[1] as u64)], &[(0, 0xA0), (1, 0xA1), (2, 0xB1)]);
        check(0x1F, &[(1, r[1] as u64)], &[(0, 0xA0), (1, 0xA1)]);
        check(0x21, &[(0, r[0] as u64)], &[(0, 0xA0)]);
        check(0x22, &[(0, r[0] as u64), (1, r[1] as u64), (2, r[2] as u64)], &[(0, 0xA0)]);
        check(0x26, &[(0, r[0] as u64), (1, r[1] as u64), (2, r[2] as u64)], &[(0, 0xA0)]);
        check(0x27, &[(0, r[0] as u64), (1, r[1] as u64)], &[(0, 0xA0)]);
    }

    #[test]
    fn numbers_are_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for r in ROWS {
            assert!(seen.insert(r.number), "{:#x} twice", r.number);
        }
    }

    #[test]
    fn dispatch_runs_the_handler_and_refuses_unknown_numbers() {
        let mut r = regs();
        r[1] = 0x4000_0000;
        let got = dispatch(0x01, &mut r, &mut |x| {
            assert_eq!(x[1], 0x4000_0000);
            x[0] = 0;
            x[1] = 0x8000_0000;
        });
        assert_eq!(got.map(|r| r.name), Some("SetHeapSize"));
        assert_eq!((r[0], r[1]), (0, 0x8000_0000));
        let before = r;
        assert!(dispatch(0x7F, &mut r, &mut |_| panic!("no handler for an unknown number")).is_none());
        assert_eq!(r, before);
        // WaitForAddress type 3 (the 64-bit compare) is refused without the handler
        r[1] = 3;
        dispatch(0x34, &mut r, &mut |_| panic!("not reached"));
        assert_eq!(r[0], 0xF001);
    }
}
