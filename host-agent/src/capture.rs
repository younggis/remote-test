use crate::window::{
    ensure_window_restored_and_foreground, get_monitor_for_window, get_window_extended_bounds,
    get_window_title, PRIMARY_MONITOR_HWND,
};
use anyhow::{anyhow, Result};
use bytes::Bytes;
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use openh264::encoder::{Encoder, EncoderConfig, RateControlMode};
use openh264::formats::YUVSlices;
use openh264::OpenH264API;
use parking_lot::{Mutex, RwLock};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};
use yuvutils_rs::{
    bgra_to_yuv420, YuvConversionMode, YuvPlanarImageMut, YuvRange, YuvStandardMatrix,
};

#[derive(Debug, Clone)]
pub struct EncodedFrame {
    pub data: Bytes,
    pub duration: Duration,
}

#[derive(Debug, Clone)]
pub struct RawFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub hwnd: isize,
    pub window_title: String,
}

struct ActiveCapture {
    hwnd: isize,
    stop_flag: Arc<AtomicBool>,
}

pub struct CaptureManager {
    max_edge: Arc<AtomicU32>,
    fps: Arc<AtomicU32>,
    bitrate: Arc<AtomicU32>,
    frame_tx: broadcast::Sender<EncodedFrame>,
    keyframe_requested: Arc<AtomicBool>,
    latest_raw: Arc<RwLock<Option<RawFrame>>>,
    active: Mutex<Option<ActiveCapture>>,
}

impl CaptureManager {
    pub fn new(max_edge: u32, fps: u32, bitrate: u32) -> Arc<Self> {
        let (frame_tx, _) = broadcast::channel(32);
        Arc::new(Self {
            max_edge: Arc::new(AtomicU32::new(max_edge)),
            fps: Arc::new(AtomicU32::new(fps)),
            bitrate: Arc::new(AtomicU32::new(bitrate)),
            frame_tx,
            keyframe_requested: Arc::new(AtomicBool::new(true)),
            latest_raw: Arc::new(RwLock::new(None)),
            active: Mutex::new(None),
        })
    }

    pub fn set_quality(&self, max_edge: u32, fps: u32, bitrate: u32) -> (u32, u32, u32) {
        let max_edge = max_edge.clamp(480, 3840);
        let fps = fps.clamp(5, 60);
        let bitrate = bitrate.clamp(200_000, 16_000_000);
        self.max_edge.store(max_edge, Ordering::Relaxed);
        self.fps.store(fps, Ordering::Relaxed);
        self.bitrate.store(bitrate, Ordering::Relaxed);
        self.request_keyframe();
        tracing::info!(
            "Updated streaming quality live: max_edge={}px, fps={}, bitrate={}bps",
            max_edge,
            fps,
            bitrate
        );
        (max_edge, fps, bitrate)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EncodedFrame> {
        self.frame_tx.subscribe()
    }

    pub fn request_keyframe(&self) {
        self.keyframe_requested.store(true, Ordering::Release);
    }

    pub fn active_hwnd(&self) -> Option<isize> {
        self.active.lock().as_ref().map(|a| a.hwnd)
    }

    pub fn latest_raw_frame(&self) -> Option<RawFrame> {
        self.latest_raw.read().clone()
    }

    pub fn stop(&self) {
        let prev = self.active.lock().take();
        if let Some(active) = prev {
            // Signal old WGC thread to exit without blocking on handle.join()
            // (a static window may not emit a new frame for several seconds).
            active.stop_flag.store(true, Ordering::Release);
        }
    }

    pub fn select_window(&self, hwnd: isize) -> Result<()> {
        ensure_window_restored_and_foreground(hwnd)?;
        self.stop();

        // For single-window targets, capture the monitor containing the window and crop to its
        // real DWM bounds so unowned popups (e.g. WeChat right-click menus) are 100% visible.
        let (target_hmonitor, monitor_origin) = if hwnd == PRIMARY_MONITOR_HWND {
            (None, (0i32, 0i32))
        } else {
            let (hmon, mon_rect) = get_monitor_for_window(hwnd)?;
            (Some(hmon), (mon_rect.left, mon_rect.top))
        };

        let stop_flag = Arc::new(AtomicBool::new(false));
        let flags = CaptureFlags {
            hwnd,
            monitor_origin,
            max_edge: self.max_edge.clone(),
            fps: self.fps.clone(),
            bitrate: self.bitrate.clone(),
            frame_tx: self.frame_tx.clone(),
            keyframe_requested: self.keyframe_requested.clone(),
            latest_raw: self.latest_raw.clone(),
            stop_flag: stop_flag.clone(),
        };

        self.request_keyframe();

        let thread_stop = stop_flag.clone();
        let _ = std::thread::Builder::new()
            .name(format!("wgc-capture-{hwnd}"))
            .spawn(move || {
                let monitor = match target_hmonitor {
                    Some(hmon) => Monitor::from_raw_hmonitor(hmon as *mut c_void),
                    None => match Monitor::primary() {
                        Ok(m) => m,
                        Err(err) => {
                            tracing::error!("Failed to get primary monitor: {err:?}");
                            return;
                        }
                    },
                };
                let settings = Settings::new(
                    monitor,
                    CursorCaptureSettings::WithCursor,
                    DrawBorderSettings::WithoutBorder,
                    SecondaryWindowSettings::Include,
                    MinimumUpdateIntervalSettings::Default,
                    DirtyRegionSettings::Default,
                    ColorFormat::Bgra8,
                    flags,
                );
                if let Err(err) = WgcCaptureHandler::start(settings) {
                    if !thread_stop.load(Ordering::Relaxed) {
                        tracing::error!("WGC capture error for hwnd={hwnd}: {err:?}");
                    }
                }
                tracing::info!("WGC capture thread exited for hwnd={hwnd}");
            })
            .map_err(|e| anyhow!("Failed to spawn WGC thread: {e}"))?;

        *self.active.lock() = Some(ActiveCapture { hwnd, stop_flag });
        tracing::info!(
            "Started WGC monitor-crop capture for hwnd={hwnd} ({})",
            get_window_title(hwnd)
        );
        Ok(())
    }
}

impl Drop for CaptureManager {
    fn drop(&mut self) {
        self.stop();
    }
}

struct CaptureFlags {
    hwnd: isize,
    monitor_origin: (i32, i32),
    max_edge: Arc<AtomicU32>,
    fps: Arc<AtomicU32>,
    bitrate: Arc<AtomicU32>,
    frame_tx: broadcast::Sender<EncodedFrame>,
    keyframe_requested: Arc<AtomicBool>,
    latest_raw: Arc<RwLock<Option<RawFrame>>>,
    stop_flag: Arc<AtomicBool>,
}

struct WgcCaptureHandler {
    flags: CaptureFlags,
    resizer: Resizer,
    encoder: Option<Encoder>,
    enc_width: u32,
    enc_height: u32,
    enc_bitrate: u32,
    enc_fps: u32,
    last_encoded_at: Option<Instant>,
    crop_buf: Vec<u8>,
    resize_buf: Vec<u8>,
}

impl WgcCaptureHandler {
    fn ensure_encoder(&mut self, width: u32, height: u32, bitrate: u32, fps: u32) -> Result<()> {
        if self.encoder.is_some()
            && self.enc_width == width
            && self.enc_height == height
            && self.enc_bitrate == bitrate
            && self.enc_fps == fps
        {
            return Ok(());
        }
        let config = EncoderConfig::new()
            .set_bitrate_bps(bitrate)
            .max_frame_rate(fps as f32)
            .rate_control_mode(RateControlMode::Bitrate)
            .enable_skip_frame(false);

        let api = OpenH264API::from_source();
        let mut encoder = Encoder::with_api_config(api, config)
            .map_err(|e| anyhow!("Failed to initialize OpenH264 encoder: {e:?}"))?;
        encoder.force_intra_frame();

        self.encoder = Some(encoder);
        self.enc_width = width;
        self.enc_height = height;
        self.enc_bitrate = bitrate;
        self.enc_fps = fps;
        tracing::info!(
            "Initialized OpenH264 encoder at {}x{} ({}fps, {}bps)",
            width,
            height,
            fps,
            bitrate
        );
        Ok(())
    }
}

impl GraphicsCaptureApiHandler for WgcCaptureHandler {
    type Flags = CaptureFlags;
    type Error = anyhow::Error;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self {
            flags: ctx.flags,
            resizer: Resizer::new(),
            encoder: None,
            enc_width: 0,
            enc_height: 0,
            enc_bitrate: 0,
            enc_fps: 0,
            last_encoded_at: None,
            crop_buf: Vec::new(),
            resize_buf: Vec::new(),
        })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        capture_control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        if self.flags.stop_flag.load(Ordering::Acquire) {
            capture_control.stop();
            return Ok(());
        }

        let cur_fps = self.flags.fps.load(Ordering::Relaxed).max(1);
        let cur_max_edge = self.flags.max_edge.load(Ordering::Relaxed).max(320);
        let cur_bitrate = self.flags.bitrate.load(Ordering::Relaxed).max(200_000);
        let min_frame_interval = Duration::from_secs_f64(1.0 / cur_fps as f64);

        let now = Instant::now();
        let force_idr = self.flags.keyframe_requested.load(Ordering::Acquire);
        if !force_idr {
            if let Some(last) = self.last_encoded_at {
                if now.duration_since(last) < min_frame_interval {
                    return Ok(());
                }
            }
        }

        let mon_w = frame.width();
        let mon_h = frame.height();
        if mon_w < 2 || mon_h < 2 {
            return Ok(());
        }

        let mut frame_buf = frame.buffer()?;
        let full_bgra = frame_buf.as_nopadding_buffer()?;

        // Crop monitor frame to target window's live DWM bounds (or use full monitor for -1)
        let (src_w, src_h, is_cropped): (u32, u32, bool) =
            if self.flags.hwnd == PRIMARY_MONITOR_HWND {
                (mon_w, mon_h, false)
            } else {
                let Ok(win_rect) = get_window_extended_bounds(self.flags.hwnd) else {
                    return Ok(());
                };
                let (ox, oy) = self.flags.monitor_origin;
                let x0 = (win_rect.left - ox).clamp(0, mon_w as i32) as u32;
                let y0 = (win_rect.top - oy).clamp(0, mon_h as i32) as u32;
                let x1 = (win_rect.right - ox).clamp(0, mon_w as i32) as u32;
                let y1 = (win_rect.bottom - oy).clamp(0, mon_h as i32) as u32;
                let cw = x1.saturating_sub(x0);
                let ch = y1.saturating_sub(y0);
                if cw < 2 || ch < 2 {
                    return Ok(());
                }
                crop_bgra(full_bgra, mon_w, x0, y0, cw, ch, &mut self.crop_buf);
                (cw, ch, true)
            };

        // Store latest full-resolution uncompressed BGRA frame for feedback & AI self-check
        {
            let bgra_slice: &[u8] = if is_cropped { &self.crop_buf } else { full_bgra };
            let title = get_window_title(self.flags.hwnd);
            let mut guard = self.flags.latest_raw.write();
            *guard = Some(RawFrame {
                width: src_w,
                height: src_h,
                bgra: bgra_slice.to_vec(),
                hwnd: self.flags.hwnd,
                window_title: title,
            });
        }

        // Skip encoding if no WebRTC viewers are subscribed
        if self.flags.frame_tx.receiver_count() == 0 {
            return Ok(());
        }

        let (dst_w, dst_h) = compute_even_target_dims(src_w, src_h, cur_max_edge);
        self.ensure_encoder(dst_w, dst_h, cur_bitrate, cur_fps)?;

        // Resize if dimensions differ (always produces even dst_w x dst_h)
        let bgra_for_yuv: &[u8] = if dst_w != src_w || dst_h != src_h {
            let needed = (dst_w as usize) * (dst_h as usize) * 4;
            if self.resize_buf.len() != needed {
                self.resize_buf.resize(needed, 0);
            }
            let bgra_slice: &[u8] = if is_cropped { &self.crop_buf } else { full_bgra };
            let src_img = ImageRef::new(src_w, src_h, bgra_slice, PixelType::U8x4)
                .map_err(|e| anyhow!("fast_image_resize src error: {e:?}"))?;
            let mut dst_img =
                Image::from_slice_u8(dst_w, dst_h, &mut self.resize_buf, PixelType::U8x4)
                    .map_err(|e| anyhow!("fast_image_resize dst error: {e:?}"))?;
            self.resizer
                .resize(
                    &src_img,
                    &mut dst_img,
                    &ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3)),
                )
                .map_err(|e| anyhow!("fast_image_resize resize error: {e:?}"))?;
            &self.resize_buf
        } else if is_cropped {
            &self.crop_buf
        } else {
            full_bgra
        };

        // BGRA -> I420 (YUV420p)
        let mut yuv = YuvPlanarImageMut::<u8>::alloc(dst_w, dst_h, yuvutils_rs::YuvChromaSubsampling::Yuv420);
        bgra_to_yuv420(
            &mut yuv,
            bgra_for_yuv,
            dst_w * 4,
            YuvRange::Limited,
            YuvStandardMatrix::Bt601,
            YuvConversionMode::Balanced,
        )
        .map_err(|e| anyhow!("bgra_to_yuv420 failed: {e:?}"))?;

        let y_plane = yuv.y_plane.borrow();
        let u_plane = yuv.u_plane.borrow();
        let v_plane = yuv.v_plane.borrow();

        let yuv_slices = YUVSlices::new(
            (y_plane.as_ref(), u_plane.as_ref(), v_plane.as_ref()),
            (dst_w as usize, dst_h as usize),
            (
                yuv.y_stride as usize,
                yuv.u_stride as usize,
                yuv.v_stride as usize,
            ),
        );

        let encoder = self.encoder.as_mut().expect("encoder initialized");
        if self.flags.keyframe_requested.swap(false, Ordering::AcqRel) {
            encoder.force_intra_frame();
        }

        let bitstream = encoder
            .encode(&yuv_slices)
            .map_err(|e| anyhow!("OpenH264 encode failed: {e:?}"))?;
        let encoded_bytes = bitstream.to_vec();

        if !encoded_bytes.is_empty() {
            let duration = self
                .last_encoded_at
                .map(|last| now.duration_since(last).clamp(Duration::from_millis(10), Duration::from_millis(200)))
                .unwrap_or(min_frame_interval);
            self.last_encoded_at = Some(now);

            let _ = self.flags.frame_tx.send(EncodedFrame {
                data: Bytes::from(encoded_bytes),
                duration,
            });
        }

        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        tracing::info!("Captured window closed (hwnd={})", self.flags.hwnd);
        Ok(())
    }
}

/// Crops a rectangular region `(x0, y0, cw, ch)` from a tightly-packed BGRA buffer of width `src_w`.
pub fn crop_bgra(
    src: &[u8],
    src_w: u32,
    x0: u32,
    y0: u32,
    cw: u32,
    ch: u32,
    dst: &mut Vec<u8>,
) {
    let row_bytes = (cw as usize) * 4;
    let src_stride = (src_w as usize) * 4;
    let needed = row_bytes * (ch as usize);
    if dst.len() != needed {
        dst.resize(needed, 0);
    }
    let x_offset = (x0 as usize) * 4;
    for row in 0..(ch as usize) {
        let src_start = ((y0 as usize) + row) * src_stride + x_offset;
        let dst_start = row * row_bytes;
        dst[dst_start..dst_start + row_bytes]
            .copy_from_slice(&src[src_start..src_start + row_bytes]);
    }
}

/// Computes target dimensions scaled so max(w, h) <= max_edge, guaranteed even and >= 2.
pub fn compute_even_target_dims(src_w: u32, src_h: u32, max_edge: u32) -> (u32, u32) {
    let long = src_w.max(src_h);
    let (w, h) = if long > max_edge && max_edge >= 2 {
        let scale = max_edge as f64 / long as f64;
        (
            ((src_w as f64 * scale).round() as u32).max(2),
            ((src_h as f64 * scale).round() as u32).max(2),
        )
    } else {
        (src_w.max(2), src_h.max(2))
    };
    let even_w = (w & !1).max(2);
    let even_h = (h & !1).max(2);
    (even_w, even_h)
}

#[cfg(test)]
mod tests {
    use super::{compute_even_target_dims, crop_bgra};

    #[test]
    fn even_dims_preserves_and_aligns() {
        assert_eq!(compute_even_target_dims(1920, 1080, 1280), (1280, 720));
        assert_eq!(compute_even_target_dims(1279, 719, 1280), (1278, 718));
        assert_eq!(compute_even_target_dims(3840, 2160, 1280), (1280, 720));
        let (w, h) = compute_even_target_dims(1365, 767, 1280);
        assert_eq!(w % 2, 0);
        assert_eq!(h % 2, 0);
        assert!(w <= 1280 && h <= 1280);
    }

    #[test]
    fn crop_bgra_extracts_exact_subrect() {
        // 4x4 image where pixel (x, y) = [x, y, 0, 255]
        let mut src = Vec::with_capacity(4 * 4 * 4);
        for y in 0..4u8 {
            for x in 0..4u8 {
                src.extend_from_slice(&[x, y, 0, 255]);
            }
        }
        let mut dst = Vec::new();
        crop_bgra(&src, 4, 1, 2, 2, 2, &mut dst);
        assert_eq!(dst.len(), 2 * 2 * 4);
        assert_eq!(&dst[0..4], &[1, 2, 0, 255]);
        assert_eq!(&dst[4..8], &[2, 2, 0, 255]);
        assert_eq!(&dst[8..12], &[1, 3, 0, 255]);
        assert_eq!(&dst[12..16], &[2, 3, 0, 255]);
    }
}
