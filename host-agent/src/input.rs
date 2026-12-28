use crate::window::{
    ensure_window_restored_and_foreground, get_window_extended_bounds, get_window_title,
};
use anyhow::{anyhow, Result};
use chrono::Utc;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::mem::size_of;
use std::sync::Arc;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
    MOUSEINPUT, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1,
    VK_F10, VK_F11, VK_F12, VK_F2, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_HOME,
    VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB,
    VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

const MAX_TRACE_EVENTS: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputTraceEvent {
    pub timestamp: String,
    pub action: String,
    pub detail: serde_json::Value,
    pub window_title: Option<String>,
}

pub struct InputController {
    trace: Mutex<VecDeque<InputTraceEvent>>,
}

impl InputController {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            trace: Mutex::new(VecDeque::with_capacity(MAX_TRACE_EVENTS)),
        })
    }

    pub fn record_event(&self, action: &str, detail: serde_json::Value, window_title: Option<String>) {
        let mut guard = self.trace.lock();
        if guard.len() >= MAX_TRACE_EVENTS {
            guard.pop_front();
        }
        guard.push_back(InputTraceEvent {
            timestamp: Utc::now().to_rfc3339(),
            action: action.to_string(),
            detail,
            window_title,
        });
    }

    pub fn recent_events(&self) -> Vec<InputTraceEvent> {
        self.trace.lock().iter().cloned().collect()
    }

    pub fn mouse_click(&self, hwnd: isize, u: f64, v: f64, button: &str, double: bool) -> Result<()> {
        ensure_window_restored_and_foreground(hwnd)?;
        let (abs_x, abs_y) = map_window_uv_to_vdesk(hwnd, u, v)?;

        let (down_flag, up_flag) = match button {
            "right" => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
            "middle" => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
            _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        };

        let move_flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;

        let click_once = || -> Result<()> {
            let inputs = [
                make_mouse_input(abs_x, abs_y, 0, move_flags),
                make_mouse_input(abs_x, abs_y, 0, move_flags | down_flag),
                make_mouse_input(abs_x, abs_y, 0, move_flags | up_flag),
            ];
            send_inputs(&inputs)
        };

        click_once()?;
        if double {
            std::thread::sleep(std::time::Duration::from_millis(35));
            click_once()?;
        }

        self.record_event(
            "mouse_click",
            serde_json::json!({ "u": u, "v": v, "button": button, "double": double }),
            Some(get_window_title(hwnd)),
        );
        Ok(())
    }

    pub fn mouse_scroll(&self, hwnd: isize, u: f64, v: f64, dx: i32, dy: i32) -> Result<()> {
        ensure_window_restored_and_foreground(hwnd)?;
        let (abs_x, abs_y) = map_window_uv_to_vdesk(hwnd, u, v)?;
        let move_flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;

        let mut inputs = vec![make_mouse_input(abs_x, abs_y, 0, move_flags)];
        if dy != 0 {
            inputs.push(make_mouse_input(abs_x, abs_y, dy as u32, MOUSEEVENTF_WHEEL));
        }
        if dx != 0 {
            inputs.push(make_mouse_input(abs_x, abs_y, dx as u32, MOUSEEVENTF_HWHEEL));
        }
        send_inputs(&inputs)?;

        self.record_event(
            "mouse_scroll",
            serde_json::json!({ "u": u, "v": v, "dx": dx, "dy": dy }),
            Some(get_window_title(hwnd)),
        );
        Ok(())
    }

    pub fn input_text(&self, hwnd: isize, text: &str) -> Result<()> {
        ensure_window_restored_and_foreground(hwnd)?;
        let mut inputs: Vec<INPUT> = Vec::with_capacity(text.len() * 2);

        for unit in text.encode_utf16() {
            if unit == b'\n' as u16 {
                inputs.push(make_vk_input(VK_RETURN, false));
                inputs.push(make_vk_input(VK_RETURN, true));
                continue;
            }
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }

        if !inputs.is_empty() {
            send_inputs(&inputs)?;
        }

        self.record_event(
            "input_text",
            serde_json::json!({ "text": text }),
            Some(get_window_title(hwnd)),
        );
        Ok(())
    }

    pub fn key_combo(&self, hwnd: isize, keys: &[String]) -> Result<()> {
        ensure_window_restored_and_foreground(hwnd)?;
        let mut vks = Vec::with_capacity(keys.len());
        for k in keys {
            let vk = parse_virtual_key(k)
                .ok_or_else(|| anyhow!("Unsupported key name in combo: '{k}'"))?;
            vks.push(vk);
        }
        if vks.is_empty() {
            return Ok(());
        }

        let mut inputs = Vec::with_capacity(vks.len() * 2);
        for &vk in &vks {
            inputs.push(make_vk_input(vk, false));
        }
        for &vk in vks.iter().rev() {
            inputs.push(make_vk_input(vk, true));
        }
        send_inputs(&inputs)?;

        self.record_event(
            "key_combo",
            serde_json::json!({ "keys": keys }),
            Some(get_window_title(hwnd)),
        );
        Ok(())
    }
}

fn map_window_uv_to_vdesk(hwnd: isize, u: f64, v: f64) -> Result<(i32, i32)> {
    let rect = get_window_extended_bounds(hwnd)?;
    let (vleft, vtop, vwidth, vheight) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    Ok(map_normalized_to_virtual_desktop(
        rect.left,
        rect.top,
        rect.right,
        rect.bottom,
        u,
        v,
        vleft,
        vtop,
        vwidth,
        vheight,
    ))
}

/// Pure coordinate mapping function matching docs/design.md virtual desktop formula.
#[allow(clippy::too_many_arguments)]
pub fn map_normalized_to_virtual_desktop(
    rect_left: i32,
    rect_top: i32,
    rect_right: i32,
    rect_bottom: i32,
    u: f64,
    v: f64,
    vdesk_left: i32,
    vdesk_top: i32,
    vdesk_width: i32,
    vdesk_height: i32,
) -> (i32, i32) {
    let u = u.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let px = rect_left as f64 + u * (rect_right - rect_left) as f64;
    let py = rect_top as f64 + v * (rect_bottom - rect_top) as f64;
    let vw = vdesk_width.max(1) as f64;
    let vh = vdesk_height.max(1) as f64;
    let abs_x = (((px - vdesk_left as f64) * 65535.0) / vw)
        .round()
        .clamp(0.0, 65535.0) as i32;
    let abs_y = (((py - vdesk_top as f64) * 65535.0) / vh)
        .round()
        .clamp(0.0, 65535.0) as i32;
    (abs_x, abs_y)
}

fn make_mouse_input(
    dx: i32,
    dy: i32,
    mouse_data: u32,
    flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS,
) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: mouse_data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn make_vk_input(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if key_up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_inputs(inputs: &[INPUT]) -> Result<()> {
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    if sent == 0 {
        return Err(anyhow!(
            "SendInput returned 0 (check UIPI / administrator privilege level of target window)"
        ));
    }
    Ok(())
}

fn parse_virtual_key(key: &str) -> Option<VIRTUAL_KEY> {
    let lower = key.trim().to_ascii_lowercase();
    match lower.as_str() {
        "ctrl" | "control" => Some(VK_CONTROL),
        "alt" => Some(VK_MENU),
        "shift" => Some(VK_SHIFT),
        "win" | "meta" | "super" => Some(VK_LWIN),
        "enter" | "return" => Some(VK_RETURN),
        "esc" | "escape" => Some(VK_ESCAPE),
        "tab" => Some(VK_TAB),
        "backspace" | "bs" => Some(VK_BACK),
        "delete" | "del" => Some(VK_DELETE),
        "space" => Some(VK_SPACE),
        "up" | "arrowup" => Some(VK_UP),
        "down" | "arrowdown" => Some(VK_DOWN),
        "left" | "arrowleft" => Some(VK_LEFT),
        "right" | "arrowright" => Some(VK_RIGHT),
        "home" => Some(VK_HOME),
        "end" => Some(VK_END),
        "pageup" | "pgup" => Some(VK_PRIOR),
        "pagedown" | "pgdn" => Some(VK_NEXT),
        "f1" => Some(VK_F1),
        "f2" => Some(VK_F2),
        "f3" => Some(VK_F3),
        "f4" => Some(VK_F4),
        "f5" => Some(VK_F5),
        "f6" => Some(VK_F6),
        "f7" => Some(VK_F7),
        "f8" => Some(VK_F8),
        "f9" => Some(VK_F9),
        "f10" => Some(VK_F10),
        "f11" => Some(VK_F11),
        "f12" => Some(VK_F12),
        s if s.len() == 1 => {
            let b = s.as_bytes()[0];
            if b.is_ascii_lowercase() {
                Some(VIRTUAL_KEY(b.to_ascii_uppercase() as u16))
            } else if b.is_ascii_digit() {
                Some(VIRTUAL_KEY(b as u16))
            } else {
                None
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_single_monitor_center() {
        let (ax, ay) = map_normalized_to_virtual_desktop(0, 0, 1920, 1080, 0.5, 0.5, 0, 0, 1920, 1080);
        assert!((ax - 32768).abs() <= 1);
        assert!((ay - 32768).abs() <= 1);
    }

    #[test]
    fn maps_multi_monitor_negative_origin() {
        // Left monitor: [-1920, 0), Primary monitor: [0, 1920) -> virtual width 3840
        let (ax, ay) = map_normalized_to_virtual_desktop(
            -1920, 0, 0, 1080, 0.5, 0.5, -1920, 0, 3840, 1080,
        );
        // Center of left monitor is 1/4 across virtual desktop
        assert!((ax - 16384).abs() <= 1);
        assert!((ay - 32768).abs() <= 1);
    }

    #[test]
    fn ring_buffer_caps_at_20() {
        let ctrl = InputController::new();
        for i in 0..30 {
            ctrl.record_event("mouse_click", serde_json::json!({ "i": i }), None);
        }
        let events = ctrl.recent_events();
        assert_eq!(events.len(), 20);
        assert_eq!(events[0].detail["i"], 10);
        assert_eq!(events[19].detail["i"], 29);
    }
}
