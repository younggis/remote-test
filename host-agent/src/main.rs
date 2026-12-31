mod capture;
mod config;
mod feedback;
mod hotkey;
mod input;
mod protocol;
mod rtc;
mod server;
mod window;

use anyhow::Result;
use capture::CaptureManager;
use clap::Parser;
use config::{AppConfig, CliArgs};
use input::InputController;
use protocol::{ClientMessage, HostMessage};
use rtc::{send_dc_message, RtcManager};
use server::{build_router, AppState};
use std::sync::Arc;
use tracing_subscriber::EnvFilter;
use window::{enumerate_windows, get_window_extended_bounds, get_window_title};

#[tokio::main]
async fn main() -> Result<()> {
    // CRITICAL: Must be called before any Win32 / DWM / SendInput calls
    window::enable_per_monitor_v2_dpi();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cli = CliArgs::parse();
    let config = Arc::new(AppConfig::from_cli(cli));

    if !config.allow_sleep {
        window::prevent_sleep_and_lock();
    }

    let capture = CaptureManager::new(config.max_edge, config.fps, config.bitrate);
    let input = InputController::new();
    let rtc = RtcManager::new(capture.clone());

    // Wire DataChannel command dispatcher (control + feedback)
    {
        let capture_cmd = capture.clone();
        let input_cmd = input.clone();
        let feedback_dir = config.feedback_dir.clone();
        rtc.set_command_handler(Arc::new(move |cmd, dc| {
            let capture = capture_cmd.clone();
            let input = input_cmd.clone();
            let feedback_dir = feedback_dir.clone();
            tokio::task::spawn_blocking(move || match cmd {
                ClientMessage::ListWindows => {
                    let resp = HostMessage::WindowList {
                        windows: enumerate_windows(),
                        active_hwnd: capture.active_hwnd(),
                    };
                    send_dc_message(dc, &resp);
                }
                ClientMessage::SelectWindow { hwnd } => match capture.select_window(hwnd) {
                    Ok(()) => {
                        let (w, h) = get_window_extended_bounds(hwnd)
                            .map(|r| (r.right - r.left, r.bottom - r.top))
                            .unwrap_or((0, 0));
                        send_dc_message(
                            dc,
                            &HostMessage::ActiveWindowChanged {
                                hwnd,
                                title: get_window_title(hwnd),
                                width: w,
                                height: h,
                            },
                        );
                    }
                    Err(err) => send_dc_message(
                        dc,
                        &HostMessage::Error {
                            message: format!("Failed to select window {hwnd}: {err}"),
                        },
                    ),
                },
                ClientMessage::MouseClick {
                    u,
                    v,
                    button,
                    double,
                } => {
                    let Some(hwnd) = capture.active_hwnd() else {
                        send_dc_message(
                            dc,
                            &HostMessage::Error {
                                message: "No active window selected".to_string(),
                            },
                        );
                        return;
                    };
                    if let Err(err) = input.mouse_click(hwnd, u, v, &button, double) {
                        send_dc_message(
                            dc,
                            &HostMessage::Error {
                                message: format!("mouse_click failed: {err}"),
                            },
                        );
                    }
                }
                ClientMessage::MouseScroll { u, v, dx, dy } => {
                    if let Some(hwnd) = capture.active_hwnd() {
                        if let Err(err) = input.mouse_scroll(hwnd, u, v, dx, dy) {
                            send_dc_message(
                                dc,
                                &HostMessage::Error {
                                    message: format!("mouse_scroll failed: {err}"),
                                },
                            );
                        }
                    }
                }
                ClientMessage::InputText { text } => {
                    if let Some(hwnd) = capture.active_hwnd() {
                        if let Err(err) = input.input_text(hwnd, &text) {
                            send_dc_message(
                                dc,
                                &HostMessage::Error {
                                    message: format!("input_text failed: {err}"),
                                },
                            );
                        }
                    }
                }
                ClientMessage::KeyCombo { keys } => {
                    if let Some(hwnd) = capture.active_hwnd() {
                        if let Err(err) = input.key_combo(hwnd, &keys) {
                            send_dc_message(
                                dc,
                                &HostMessage::Error {
                                    message: format!("key_combo failed: {err}"),
                                },
                            );
                        }
                    }
                }
                ClientMessage::RequestKeyframe => {
                    capture.request_keyframe();
                }
                ClientMessage::SetQuality {
                    max_edge,
                    fps,
                    bitrate,
                } => {
                    let (e, f, b) = capture.set_quality(max_edge, fps, bitrate);
                    send_dc_message(
                        dc,
                        &HostMessage::QualityChanged {
                            max_edge: e,
                            fps: f,
                            bitrate: b,
                        },
                    );
                }
                ClientMessage::Ping => {}
                ClientMessage::SubmitFeedback { note, annotations } => {
                    let Some(raw_frame) = capture.latest_raw_frame() else {
                        send_dc_message(
                            dc,
                            &HostMessage::Error {
                                message: "No captured frame available for feedback".to_string(),
                            },
                        );
                        return;
                    };
                    let recent = input.recent_events();
                    match feedback::save_feedback(&feedback_dir, &raw_frame, &note, &annotations, recent)
                    {
                        Ok(saved) => {
                            send_dc_message(
                                dc,
                                &HostMessage::FeedbackSaved {
                                    id: saved.id,
                                    annotated_path: saved.annotated_path.to_string_lossy().to_string(),
                                },
                            );
                        }
                        Err(err) => {
                            send_dc_message(
                                dc,
                                &HostMessage::Error {
                                    message: format!("Failed to save feedback: {err}"),
                                },
                            );
                        }
                    }
                }
            });
        }));
    }

    let state = AppState {
        config: config.clone(),
        capture: capture.clone(),
        rtc,
    };

    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind(&config.bind).await?;

    hotkey::print_pairing_banner(&config.pairing_url(), &config.token);
    let emergency_rx = hotkey::spawn_emergency_exit_hotkey();

    tracing::info!(
        "Listening on http://{} | web_dir={:?} | feedback_dir={:?}",
        config.bind,
        config.web_dir,
        config.feedback_dir
    );

    let capture_shutdown = capture.clone();
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {
                    tracing::info!("Ctrl+C received, shutting down...");
                }
                _ = emergency_rx => {
                    tracing::warn!("Emergency hotkey received, shutting down immediately...");
                }
            }
            capture_shutdown.stop();
            window::restore_sleep_policy();
        })
        .await?;

    Ok(())
}
