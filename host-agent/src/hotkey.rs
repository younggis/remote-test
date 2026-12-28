use qrcode::render::unicode;
use qrcode::QrCode;
use tokio::sync::oneshot;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

const EMERGENCY_HOTKEY_ID: i32 = 0x5254; // "RT"

/// Prints a scannable pairing URL and compact Unicode QR code to stdout.
pub fn print_pairing_banner(url: &str, token: &str) {
    println!("\n========================================================");
    println!("  RemoteTest Bridge - Host Agent Ready");
    println!("========================================================");
    println!("  Pairing URL : {url}");
    println!("  Session Token: {token}");
    println!("  Emergency Exit Hotkey: Ctrl + Alt + Shift + Q");
    println!("--------------------------------------------------------");
    match QrCode::new(url.as_bytes()) {
        Ok(code) => {
            let rendered = code
                .render::<unicode::Dense1x2>()
                .dark_color(unicode::Dense1x2::Light)
                .light_color(unicode::Dense1x2::Dark)
                .quiet_zone(true)
                .build();
            println!("{rendered}");
        }
        Err(err) => {
            tracing::warn!("Failed to generate QR code: {err}");
        }
    }
    println!("  Tip: Expose via Tailscale HTTPS:");
    println!("       tailscale serve --bg http://127.0.0.1:8765");
    println!("========================================================\n");
}

/// Spawns a Win32 message-loop thread registering global Ctrl+Alt+Shift+Q emergency exit hotkey.
/// When triggered, fires the returned oneshot receiver.
pub fn spawn_emergency_exit_hotkey() -> oneshot::Receiver<()> {
    let (tx, rx) = oneshot::channel();
    let _ = std::thread::Builder::new()
        .name("emergency-hotkey".to_string())
        .spawn(move || unsafe {
            let modifiers = MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT;
            if let Err(err) = RegisterHotKey(None, EMERGENCY_HOTKEY_ID, modifiers, b'Q' as u32) {
                tracing::warn!("Could not register Ctrl+Alt+Shift+Q hotkey: {err:?}");
                return;
            }
            tracing::info!("Registered global emergency exit hotkey: Ctrl+Alt+Shift+Q");
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if msg.message == WM_HOTKEY && msg.wParam.0 as i32 == EMERGENCY_HOTKEY_ID {
                    tracing::warn!("Emergency exit hotkey Ctrl+Alt+Shift+Q triggered! Shutting down...");
                    let _ = tx.send(());
                    break;
                }
            }
            let _ = UnregisterHotKey(None, EMERGENCY_HOTKEY_ID);
        });
    rx
}
