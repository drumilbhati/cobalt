//! Opt-in webcam capture (`nokhwa`) and on-device face detection (`tract-onnx`).
//!
//! Runs on a dedicated low-FPS background thread (default every 3s) so CPU
//! and battery impact stay minimal during coding assessments.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, RgbImage};
use nokhwa::pixel_format::RgbFormat;
use nokhwa::utils::{CameraIndex, RequestedFormat, RequestedFormatType};
use nokhwa::Camera;
use sha2::{Digest, Sha256};
use tract_onnx::prelude::*;
use tract_onnx::tract_hir::tract_ndarray::Array4;

/// Default UltraFace-RFB-320 ONNX model filename cached in `~/.cobalt/models/`.
pub const FACE_MODEL_FILENAME: &str = "version-RFB-320.onnx";

/// Official ONNX Model Zoo URL for UltraFace-RFB-320 (~1.2 MB).
pub const FACE_MODEL_URL: &str = "https://github.com/onnx/models/raw/main/validated/vision/body_analysis/ultraface/models/version-RFB-320.onnx";

const MODEL_INPUT_WIDTH: u32 = 320;
const MODEL_INPUT_HEIGHT: u32 = 240;
const FACE_SCORE_THRESHOLD: f32 = 0.70;
const NMS_IOU_THRESHOLD: f32 = 0.30;

/// Normalized bounding box `[0.0, 1.0]` returned by [`FaceDetector`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceBox {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub score: f32,
}

/// One low-FPS webcam proctoring observation emitted by [`CameraProctorHandle`].
#[derive(Debug, Clone)]
pub struct CameraSample {
    pub captured_at: DateTime<Utc>,
    pub face_count: usize,
    pub camera_available: bool,
    pub permission_granted: bool,
    pub jpeg_bytes: Option<Vec<u8>>,
    pub sha256_hex: Option<String>,
    pub error: Option<String>,
}

/// Pure-Rust ONNX face detector backed by `tract-onnx` (UltraFace-RFB-320).
pub struct FaceDetector {
    plan: Arc<TypedSimplePlan>,
}

impl FaceDetector {
    /// Loads and optimizes an UltraFace-RFB-320 `.onnx` model from disk.
    pub fn from_onnx_path(path: &Path) -> Result<Self> {
        let model = tract_onnx::onnx()
            .model_for_path(path)
            .with_context(|| format!("failed to load ONNX face model from {}", path.display()))?
            .with_input_fact(
                0,
                f32::fact([
                    1,
                    3,
                    MODEL_INPUT_HEIGHT as usize,
                    MODEL_INPUT_WIDTH as usize,
                ])
                .into(),
            )?
            .into_optimized()?
            .into_runnable()?;
        Ok(Self { plan: model })
    }

    /// Runs face detection on an RGB frame and returns NMS-filtered [`FaceBox`]es.
    pub fn detect(&self, rgb: &RgbImage) -> Result<Vec<FaceBox>> {
        let resized = DynamicImage::ImageRgb8(rgb.clone()).resize_exact(
            MODEL_INPUT_WIDTH,
            MODEL_INPUT_HEIGHT,
            FilterType::Triangle,
        );
        let resized_rgb = resized.to_rgb8();

        let w = MODEL_INPUT_WIDTH as usize;
        let h = MODEL_INPUT_HEIGHT as usize;
        let plane = w * h;
        let mut chw = vec![0.0_f32; 3 * plane];
        for (idx, pixel) in resized_rgb.pixels().enumerate() {
            chw[idx] = (f32::from(pixel[0]) - 127.0) / 128.0;
            chw[plane + idx] = (f32::from(pixel[1]) - 127.0) / 128.0;
            chw[2 * plane + idx] = (f32::from(pixel[2]) - 127.0) / 128.0;
        }

        let input_tensor: Tensor = Array4::from_shape_vec((1, 3, h, w), chw)?.into();
        let outputs = self.plan.run(tvec!(input_tensor.into()))?;
        if outputs.len() < 2 {
            anyhow::bail!(
                "expected 2 output tensors from face model, got {}",
                outputs.len()
            );
        }

        let scores = outputs[0].to_plain_array_view::<f32>()?;
        let boxes = outputs[1].to_plain_array_view::<f32>()?;

        let num_anchors = scores.shape().get(1).copied().unwrap_or(0);
        let mut candidates = Vec::new();
        for i in 0..num_anchors {
            let face_score = scores[[0, i, 1]];
            if face_score >= FACE_SCORE_THRESHOLD {
                let x1 = boxes[[0, i, 0]].clamp(0.0, 1.0);
                let y1 = boxes[[0, i, 1]].clamp(0.0, 1.0);
                let x2 = boxes[[0, i, 2]].clamp(0.0, 1.0);
                let y2 = boxes[[0, i, 3]].clamp(0.0, 1.0);
                if x2 > x1 && y2 > y1 {
                    candidates.push(FaceBox {
                        x1,
                        y1,
                        x2,
                        y2,
                        score: face_score,
                    });
                }
            }
        }

        Ok(non_max_suppression(candidates, NMS_IOU_THRESHOLD))
    }
}

fn non_max_suppression(mut boxes: Vec<FaceBox>, iou_threshold: f32) -> Vec<FaceBox> {
    boxes.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept = Vec::new();
    for candidate in boxes {
        let suppressed = kept
            .iter()
            .any(|existing: &FaceBox| box_iou(existing, &candidate) >= iou_threshold);
        if !suppressed {
            kept.push(candidate);
        }
    }
    kept
}

fn box_iou(a: &FaceBox, b: &FaceBox) -> f32 {
    let ix1 = a.x1.max(b.x1);
    let iy1 = a.y1.max(b.y1);
    let ix2 = a.x2.min(b.x2);
    let iy2 = a.y2.min(b.y2);
    let iw = (ix2 - ix1).max(0.0);
    let ih = (iy2 - iy1).max(0.0);
    let inter = iw * ih;
    if inter <= 0.0 {
        return 0.0;
    }
    let area_a = (a.x2 - a.x1).max(0.0) * (a.y2 - a.y1).max(0.0);
    let area_b = (b.x2 - b.x1).max(0.0) * (b.y2 - b.y1).max(0.0);
    let union = area_a + area_b - inter;
    if union <= 0.0 {
        0.0
    } else {
        inter / union
    }
}

/// Handle to a running background webcam capture + face-detection worker.
pub struct CameraProctorHandle {
    stop_flag: Arc<AtomicBool>,
    rx: mpsc::Receiver<CameraSample>,
}

impl CameraProctorHandle {
    /// Spawns a background camera polling thread.
    pub fn start(
        model_path: Option<PathBuf>,
        poll_interval: Duration,
        heartbeat_interval: Duration,
    ) -> Self {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop_flag);
        let (tx, rx) = mpsc::channel();

        let _ = std::thread::Builder::new()
            .name("cobalt-cam-proctor".to_string())
            .spawn(move || {
                run_camera_loop(
                    stop_clone,
                    tx,
                    model_path,
                    poll_interval.max(Duration::from_secs(1)),
                    heartbeat_interval.max(Duration::from_secs(10)),
                );
            });

        Self { stop_flag, rx }
    }

    /// Drains pending observations and returns the most recent sample, if any.
    pub fn poll_latest(&self) -> Option<CameraSample> {
        self.rx.try_iter().last()
    }

    /// Signals the background camera thread to stop and release the webcam.
    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::Relaxed);
    }
}

impl Drop for CameraProctorHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_camera_loop(
    stop_flag: Arc<AtomicBool>,
    tx: mpsc::Sender<CameraSample>,
    model_path: Option<PathBuf>,
    poll_interval: Duration,
    heartbeat_interval: Duration,
) {
    // Initialize nokhwa (triggers macOS AVFoundation permission flow when needed).
    let (init_tx, init_rx) = mpsc::channel();
    nokhwa::nokhwa_initialize(move |ok| {
        let _ = init_tx.send(ok);
    });
    let permission_ok = init_rx
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or(false);
    if !permission_ok {
        let _ = tx.send(CameraSample {
            captured_at: Utc::now(),
            face_count: 0,
            camera_available: false,
            permission_granted: false,
            jpeg_bytes: None,
            sha256_hex: None,
            error: Some("Camera permission denied or unavailable.".to_string()),
        });
        return;
    }

    let detector = model_path
        .as_deref()
        .filter(|p| p.is_file())
        .and_then(|p| FaceDetector::from_onnx_path(p).ok());

    let requested = RequestedFormat::new::<RgbFormat>(RequestedFormatType::None);
    let mut camera = match Camera::new(CameraIndex::Index(0), requested) {
        Ok(cam) => cam,
        Err(err) => {
            let _ = tx.send(CameraSample {
                captured_at: Utc::now(),
                face_count: 0,
                camera_available: false,
                permission_granted: true,
                jpeg_bytes: None,
                sha256_hex: None,
                error: Some(format!("Failed to open webcam: {err}")),
            });
            return;
        }
    };

    if let Err(err) = camera.open_stream() {
        let _ = tx.send(CameraSample {
            captured_at: Utc::now(),
            face_count: 0,
            camera_available: false,
            permission_granted: false,
            jpeg_bytes: None,
            sha256_hex: None,
            error: Some(format!("Failed to start webcam stream: {err}")),
        });
        return;
    }

    let mut last_heartbeat = Instant::now() - heartbeat_interval;

    while !stop_flag.load(Ordering::Relaxed) {
        let tick_start = Instant::now();
        match camera.frame().and_then(|f| f.decode_image::<RgbFormat>()) {
            Ok(rgb) => {
                let face_count = match &detector {
                    Some(det) => det.detect(&rgb).map(|b| b.len()).unwrap_or(1),
                    None => 1,
                };
                let is_anomaly = face_count != 1;
                let heartbeat_due = last_heartbeat.elapsed() >= heartbeat_interval;
                let (jpeg_bytes, sha256_hex) = if is_anomaly || heartbeat_due {
                    if heartbeat_due {
                        last_heartbeat = Instant::now();
                    }
                    match encode_camera_jpeg(&rgb) {
                        Ok((bytes, sha)) => (Some(bytes), Some(sha)),
                        Err(_) => (None, None),
                    }
                } else {
                    (None, None)
                };

                let _ = tx.send(CameraSample {
                    captured_at: Utc::now(),
                    face_count,
                    camera_available: true,
                    permission_granted: true,
                    jpeg_bytes,
                    sha256_hex,
                    error: None,
                });
            }
            Err(err) => {
                let _ = tx.send(CameraSample {
                    captured_at: Utc::now(),
                    face_count: 0,
                    camera_available: false,
                    permission_granted: true,
                    jpeg_bytes: None,
                    sha256_hex: None,
                    error: Some(format!("Webcam frame error: {err}")),
                });
            }
        }

        let elapsed = tick_start.elapsed();
        if elapsed < poll_interval {
            let remaining = poll_interval - elapsed;
            let step = Duration::from_millis(250);
            let mut waited = Duration::ZERO;
            while waited < remaining && !stop_flag.load(Ordering::Relaxed) {
                std::thread::sleep(step.min(remaining - waited));
                waited += step;
            }
        }
    }

    let _ = camera.stop_stream();
}

fn encode_camera_jpeg(rgb: &RgbImage) -> Result<(Vec<u8>, String)> {
    let dynamic = DynamicImage::ImageRgb8(rgb.clone());
    let resized = if dynamic.width() > 640 {
        dynamic.resize(640, 480, FilterType::Triangle)
    } else {
        dynamic
    };
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(Cursor::new(&mut out), 72);
    encoder.encode_image(&resized)?;
    let sha256_hex = hex::encode(Sha256::digest(&out));
    Ok((out, sha256_hex))
}
