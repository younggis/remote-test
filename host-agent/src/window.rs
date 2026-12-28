use crate::protocol::WindowInfo;
use anyhow::{anyhow, Result};
use std::mem::size_of;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetSystemMetrics, GetWindowLongW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, IsIconic, IsWindow, IsWindowVisible, SetForegroundWindow, ShowWindow,
    GWL_EXSTYLE, SM_CXSCREEN, SM_CYSCREEN, SW_RESTORE, WS_EX_TOOLWINDOW,
};

/// Sentinel HWND representing full Primary Monitor capture (captures unowned popup/context menus like WeChat).
pub const PRIMARY_MONITOR_HWND: isize = -1;

/// Prevents Windows from automatically sleeping, hibernating, or turning off the display
/// (which would trigger lock screen / Secure Desktop and halt WGC + SendInput) while host-agent runs.
pub fn prevent_sleep_and_lock() {
    unsafe {
        let prev = SetThreadExecutionState(
            ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED,
        );
        if prev.0 == 0 {
            tracing::warn!("SetThreadExecutionState(prevent sleep) returned 0");
        } else {
            tracing::info!(
                "Power policy: preventing auto-sleep & auto-lock while host-agent is running"
            );
        }
    }
}

/// Restores normal Windows sleep / display timeout policy on exit.
pub fn restore_sleep_policy() {
    unsafe {
        let _ = SetThreadExecutionState(ES_CONTINUOUS);
    }
}

/// Must be called as early as possible on startup so all Win32 / DWM / SendInput
/// coordinates operate in physical pixels regardless of 125%/150%/200% DPI scaling.
pub fn enable_per_monitor_v2_dpi() {
    unsafe {
        if let Err(err) = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) {
            tracing::warn!("SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2) failed: {err:?}");
        } else {
            tracing::info!("Enabled DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2");
        }
    }
}

/// Returns the true visible window bounds via DWMWA_EXTENDED_FRAME_BOUNDS
/// (excluding Windows 10/11 invisible drop-shadow borders).
/// For PRIMARY_MONITOR_HWND (-1), returns the primary monitor physical bounds.
pub fn get_window_extended_bounds(hwnd: isize) -> Result<RECT> {
    if hwnd == PRIMARY_MONITOR_HWND {
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        return Ok(RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        });
    }
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        if !IsWindow(hwnd).as_bool() {
            return Err(anyhow!("Invalid window handle: {:?}", hwnd));
        }
        let mut rect = RECT::default();
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut _,
            size_of::<RECT>() as u32,
        );
        if hr.is_ok() && (rect.right > rect.left) && (rect.bottom > rect.top) {
            return Ok(rect);
        }
        // Fallback for minimized or non-DWM windows
        GetWindowRect(hwnd, &mut rect)?;
        Ok(rect)
    }
}

pub fn get_window_title(hwnd: isize) -> String {
    if hwnd == PRIMARY_MONITOR_HWND {
        return "🖥️ 主屏幕（含右键菜单/弹窗）".to_string();
    }
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..copied as usize])
    }
}

/// Returns the HMONITOR handle and physical bounding RECT of the monitor containing `hwnd`.
pub fn get_monitor_for_window(hwnd: isize) -> Result<(isize, RECT)> {
    let h = HWND(hwnd as *mut _);
    unsafe {
        if !IsWindow(h).as_bool() {
            return Err(anyhow!("Invalid window handle: {hwnd}"));
        }
        let hmon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        if hmon.is_invalid() {
            return Err(anyhow!("MonitorFromWindow returned invalid handle for hwnd={hwnd}"));
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut info).as_bool() {
            return Err(anyhow!("GetMonitorInfoW failed for hwnd={hwnd}"));
        }
        Ok((hmon.0 as isize, info.rcMonitor))
    }
}

/// Restores the window if minimized (IsIconic) and brings it to the foreground.
pub fn ensure_window_restored_and_foreground(hwnd: isize) -> Result<()> {
    if hwnd == PRIMARY_MONITOR_HWND {
        return Ok(());
    }
    let h = HWND(hwnd as *mut _);
    unsafe {
        if !IsWindow(h).as_bool() {
            return Err(anyhow!("Window {hwnd} no longer exists"));
        }
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
        let _ = SetForegroundWindow(h);
    }
    Ok(())
}

/// Enumerates visible, non-cloaked top-level application windows with DWM bounds,
/// plus a Primary Monitor option at the top for apps with unowned popup menus (e.g. WeChat).
pub fn enumerate_windows() -> Vec<WindowInfo> {
    let mut results: Vec<WindowInfo> = Vec::new();
    let (mw, mh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    results.push(WindowInfo {
        hwnd: PRIMARY_MONITOR_HWND,
        title: "🖥️ 主屏幕（完整桌面，支持微信等右键菜单/弹窗）".to_string(),
        width: mw.max(0),
        height: mh.max(0),
    });
    let ptr = &mut results as *mut Vec<WindowInfo>;
    unsafe {
        let _ = EnumWindows(Some(enum_window_proc), LPARAM(ptr as isize));
    }
    results
}

unsafe extern "system" fn enum_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }

    // Skip tool windows (floating palettes, system overlays)
    let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
        return BOOL(1);
    }

    // Skip DWM-cloaked UWP background windows
    let mut cloaked: u32 = 0;
    let _ = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut u32 as *mut _,
        size_of::<u32>() as u32,
    );
    if cloaked != 0 {
        return BOOL(1);
    }

    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return BOOL(1);
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let copied = GetWindowTextW(hwnd, &mut buf);
    let title = String::from_utf16_lossy(&buf[..copied as usize]).trim().to_string();
    if title.is_empty() {
        return BOOL(1);
    }

    let raw_hwnd = hwnd.0 as isize;
    let (width, height) = match get_window_extended_bounds(raw_hwnd) {
        Ok(r) => (r.right - r.left, r.bottom - r.top),
        Err(_) => (0, 0),
    };

    // Include iconic windows (width/height may be small or 0) or normal windows >= 120x80
    if !IsIconic(hwnd).as_bool() && (width < 120 || height < 80) {
        return BOOL(1);
    }

    let list = &mut *(lparam.0 as *mut Vec<WindowInfo>);
    list.push(WindowInfo {
        hwnd: raw_hwnd,
        title,
        width: width.max(0),
        height: height.max(0),
    });

    BOOL(1)
}
