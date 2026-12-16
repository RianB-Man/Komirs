/// Returns the current process Working Set and Private Usage in bytes using Win32 K32GetProcessMemoryInfo.
#[cfg(windows)]
fn query_memory_counters() -> (u64, u64) {
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS_EX = zeroed();
        counters.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let ok = K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut counters as *mut PROCESS_MEMORY_COUNTERS_EX as *mut PROCESS_MEMORY_COUNTERS,
            counters.cb,
        );
        if ok != 0 {
            (
                counters.WorkingSetSize as u64,
                counters.PrivateUsage as u64,
            )
        } else {
            (0, 0)
        }
    }
}

#[cfg(not(windows))]
fn query_memory_counters() -> (u64, u64) {
    (0, 0)
}

pub fn process_memory_bytes() -> u64 {
    query_memory_counters().0
}

pub fn process_memory_mb() -> f64 {
    process_memory_bytes() as f64 / (1024.0 * 1024.0)
}

pub fn process_private_memory_bytes() -> u64 {
    query_memory_counters().1
}

pub fn process_private_memory_mb() -> f64 {
    process_private_memory_bytes() as f64 / (1024.0 * 1024.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_memory_reading_is_nonzero() {
        let ws = process_memory_bytes();
        let priv_bytes = process_private_memory_bytes();
        assert!(ws > 0, "expected non-zero WorkingSetSize on Windows");
        assert!(priv_bytes > 0, "expected non-zero PrivateUsage on Windows");
    }
}
