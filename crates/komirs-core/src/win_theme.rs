/// Synchronizes the Windows 11 native window title bar (DWMWA_USE_IMMERSIVE_DARK_MODE)
/// across top-level windows belonging to the current process.
#[cfg(windows)]
pub fn apply_windows_titlebar_theme(dark: bool) {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId};

    struct EnumState {
        pid: u32,
        dark_val: i32,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = &*(lparam as *const EnumState);
        let mut win_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut win_pid);
        if win_pid == state.pid {
            // DWMWA_USE_IMMERSIVE_DARK_MODE = 20
            let _ = DwmSetWindowAttribute(
                hwnd,
                20,
                &state.dark_val as *const i32 as *const c_void,
                std::mem::size_of::<i32>() as u32,
            );
        }
        1
    }

    let state = EnumState {
        pid: unsafe { GetCurrentProcessId() },
        dark_val: if dark { 1 } else { 0 },
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), &state as *const EnumState as LPARAM);
    }
}

#[cfg(not(windows))]
pub fn apply_windows_titlebar_theme(_dark: bool) {}
