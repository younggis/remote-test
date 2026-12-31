use crate::capture::RawFrame;
use crate::input::InputTraceEvent;
use crate::protocol::AnnotationRect;
use anyhow::{anyhow, Result};
use chrono::Local;
use image::{ImageFormat, Rgba, RgbaImage};
use imageproc::drawing::draw_hollow_rect_mut;
use imageproc::rect::Rect;
use rand::distributions::Alphanumeric;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::io::Cursor;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeedbackReport {
    pub id: String,
    pub created_at: String,
    pub status: String,
    pub note: String,
    pub hwnd: isize,
    pub window_title: String,
    pub width: u32,
    pub height: u32,
    pub annotations: Vec<AnnotationRect>,
    pub recent_actions: Vec<InputTraceEvent>,
    pub raw_path: String,
    pub annotated_path: String,
}

#[derive(Debug, Clone)]
pub struct SavedFeedback {
    pub id: String,
    pub annotated_path: PathBuf,
}

pub fn bgra_to_rgba_image(width: u32, height: u32, bgra: &[u8]) -> Result<RgbaImage> {
    let expected = (width as usize) * (height as usize) * 4;
    if bgra.len() < expected {
        return Err(anyhow!(
            "BGRA buffer too small: got {}, expected {}",
            bgra.len(),
            expected
        ));
    }
    let mut rgba = vec![0u8; expected];
    for (src, dst) in bgra[..expected].chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
        dst[0] = src[2]; // R
        dst[1] = src[1]; // G
        dst[2] = src[0]; // B
        dst[3] = 255;    // Force opaque alpha for clean PNG rendering
    }
    RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| anyhow!("Failed to construct RgbaImage ({width}x{height})"))
}

pub fn draw_red_boxes(img: &mut RgbaImage, annotations: &[AnnotationRect]) {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return;
    }
    let red = Rgba([255u8, 45u8, 85u8, 255u8]);
    let thickness = ((w.max(h) / 260) as i32).clamp(3, 10);

    for ann in annotations {
        let x0 = (ann.u.clamp(0.0, 1.0) * w as f64).round() as i32;
        let y0 = (ann.v.clamp(0.0, 1.0) * h as f64).round() as i32;
        let rw = (ann.w.clamp(0.0, 1.0) * w as f64).round() as i32;
        let rh = (ann.h.clamp(0.0, 1.0) * h as f64).round() as i32;
        if rw < 2 || rh < 2 {
            continue;
        }
        for t in 0..thickness {
            let rx = (x0 + t).clamp(0, (w as i32) - 1);
            let ry = (y0 + t).clamp(0, (h as i32) - 1);
            let cur_w = (rw - t * 2).min((w as i32) - rx);
            let cur_h = (rh - t * 2).min((h as i32) - ry);
            if cur_w >= 2 && cur_h >= 2 {
                let rect = Rect::at(rx, ry).of_size(cur_w as u32, cur_h as u32);
                draw_hollow_rect_mut(img, rect, red);
            }
        }
    }
}

pub fn save_feedback(
    feedback_root: &Path,
    raw_frame: &RawFrame,
    note: &str,
    annotations: &[AnnotationRect],
    recent_actions: Vec<InputTraceEvent>,
) -> Result<SavedFeedback> {
    let suffix: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(4)
        .map(|c| (c as char).to_ascii_lowercase())
        .collect();
    let now = Local::now();
    let id = format!("{}_{}", now.format("%Y%m%d_%H%M%S"), suffix);

    let dir = feedback_root.join(&id);
    std::fs::create_dir_all(&dir)?;

    let raw_img = bgra_to_rgba_image(raw_frame.width, raw_frame.height, &raw_frame.bgra)?;
    let raw_path = dir.join("raw.png");
    raw_img.save(&raw_path)?;

    let mut annotated_img = raw_img;
    draw_red_boxes(&mut annotated_img, annotations);
    let annotated_path = dir.join("annotated.png");
    annotated_img.save(&annotated_path)?;

    let abs_raw = std::fs::canonicalize(&raw_path).unwrap_or(raw_path);
    let abs_annotated = std::fs::canonicalize(&annotated_path).unwrap_or(annotated_path);

    let report = FeedbackReport {
        id: id.clone(),
        created_at: now.to_rfc3339(),
        status: "open".to_string(),
        note: note.to_string(),
        hwnd: raw_frame.hwnd,
        window_title: raw_frame.window_title.clone(),
        width: raw_frame.width,
        height: raw_frame.height,
        annotations: annotations.to_vec(),
        recent_actions,
        raw_path: abs_raw.to_string_lossy().to_string(),
        annotated_path: abs_annotated.to_string_lossy().to_string(),
    };

    let report_path = dir.join("report.json");
    let json = serde_json::to_string_pretty(&report)?;
    std::fs::write(&report_path, json)?;

    tracing::info!("Saved mobile feedback package: {:?}", dir);
    Ok(SavedFeedback {
        id,
        annotated_path: abs_annotated,
    })
}

pub fn encode_raw_frame_png(raw_frame: &RawFrame) -> Result<Vec<u8>> {
    let img = bgra_to_rgba_image(raw_frame.width, raw_frame.height, &raw_frame.bgra)?;
    let mut buf = Cursor::new(Vec::new());
    img.write_to(&mut buf, ImageFormat::Png)?;
    Ok(buf.into_inner())
}

pub fn encode_raw_frame_jpeg(raw_frame: &RawFrame, quality: u8) -> Result<Vec<u8>> {
    let rgba = bgra_to_rgba_image(raw_frame.width, raw_frame.height, &raw_frame.bgra)?;
    let rgb = image::DynamicImage::ImageRgba8(rgba).into_rgb8();
    let mut buf = Cursor::new(Vec::new());
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality);
    enc.encode_image(&rgb)?;
    Ok(buf.into_inner())
}

pub fn save_capture_snapshot(feedback_root: &Path, raw_frame: &RawFrame) -> Result<PathBuf> {
    let captures_dir = feedback_root
        .parent()
        .unwrap_or(feedback_root)
        .join("captures");
    std::fs::create_dir_all(&captures_dir)?;

    let now = Local::now();
    let filename = format!("capture_{}.png", now.format("%Y%m%d_%H%M%S_%3f"));
    let path = captures_dir.join(filename);

    let img = bgra_to_rgba_image(raw_frame.width, raw_frame.height, &raw_frame.bgra)?;
    img.save(&path)?;

    Ok(std::fs::canonicalize(&path).unwrap_or(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_raw_annotated_and_report_json() {
        let tmp = std::env::temp_dir().join(format!(
            "rtb_feedback_test_{}",
            Local::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let w = 64u32;
        let h = 48u32;
        // Solid blue BGRA (B=200, G=100, R=50, A=255)
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            bgra.extend_from_slice(&[200, 100, 50, 255]);
        }
        let frame = RawFrame {
            width: w,
            height: h,
            bgra,
            hwnd: 12345,
            window_title: "Test App".to_string(),
        };
        let anns = vec![AnnotationRect {
            kind: "rect".to_string(),
            u: 0.25,
            v: 0.25,
            w: 0.5,
            h: 0.5,
        }];

        let saved = save_feedback(&tmp, &frame, "Save button broken", &anns, vec![]).unwrap();
        let pkg_dir = tmp.join(&saved.id);
        assert!(pkg_dir.join("raw.png").exists());
        assert!(pkg_dir.join("annotated.png").exists());
        assert!(pkg_dir.join("report.json").exists());

        let annotated = image::open(pkg_dir.join("annotated.png")).unwrap().to_rgba8();
        // Top-left corner of the red box at (16, 12) must be red (255, 45, 85)
        let px = annotated.get_pixel(16, 12);
        assert_eq!(px.0, [255, 45, 85, 255]);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
