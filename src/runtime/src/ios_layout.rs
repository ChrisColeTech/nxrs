//! Shared by the build host and iOS runtime. The generated code contains absolute guest
//! addresses. Only the origin changes on the simulator (the Mac owns the device range).

const MIB: u64 = 1 << 20;
pub const LOW_SIZE: u64 = 4096 * MIB;
pub const MODULE_SIZE: u64 = 256 * MIB;

pub const fn low(simulator: bool) -> u64 {
    if simulator { 448 << 30 } else { 12 << 30 }
}

pub const fn first(simulator: bool) -> u64 {
    low(simulator) + LOW_SIZE
}

pub const fn kernel(simulator: bool) -> u64 {
    first(simulator) + MODULE_SIZE
}

pub fn check(simulator: bool, start: u64, end: u64) -> Result<(), String> {
    if start != first(simulator) || end <= start || end > kernel(simulator) {
        return Err(format!(
            "iOS A64: modules {start:#x}..{end:#x} must start at {:#x} and fit in {} MiB",
            first(simulator), MODULE_SIZE / MIB
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modules_must_match_target_and_leave_the_kernel_free() {
        for sim in [true, false] {
            assert!(check(sim, first(sim), kernel(sim)).is_ok());
            assert!(check(sim, first(sim), kernel(sim) + 1).is_err());
            assert!(check(sim, first(!sim), kernel(!sim)).is_err());
            assert_eq!(kernel(sim) - low(sim), LOW_SIZE + MODULE_SIZE);
        }
    }
}
