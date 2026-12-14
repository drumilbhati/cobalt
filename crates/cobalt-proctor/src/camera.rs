//! Opt-in webcam capture (`nokhwa`) and on-device ONNX inference (`tract-onnx`).
//!
//! Runs on a dedicated low-FPS background thread (default every 3s) for:
//! - Face presence & count (`version-RFB-320.onnx`)
//! - Prohibited object detection (`yolov8n.onnx`: cell phone)
//! - Head pose / gaze-away estimation (`WHENet.onnx`)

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

/// YOLOv8n ONNX model filename cached in `~/.cobalt/models/`.
pub const OBJECT_MODEL_FILENAME: &str = "yolov8n.onnx";
/// Public Hugging Face URL for YOLOv8n ONNX.
pub const OBJECT_MODEL_URL: &str = "https://huggingface.co/Kalray/yolov8/resolve/main/yolov8n.onnx";

/// WHENet head-pose ONNX model filename cached in `~/.cobalt/models/`.
pub const HEAD_POSE_MODEL_FILENAME: &str = "WHENet.onnx";
/// Public Hugging Face URL for WHENet ONNX.
pub const HEAD_POSE_MODEL_URL: &str =
    "https://huggingface.co/ykk648/face_lib/resolve/main/head_pose/WHENet.onnx";

const MODEL_INPUT_WIDTH: u32 = 320;
const MODEL_INPUT_HEIGHT: u32 = 240;
const FACE_SCORE_THRESHOLD: f32 = 0.70;
const NMS_IOU_THRESHOLD: f32 = 0.30;

const YOLO_INPUT_SIZE: u32 = 640;
const YOLO_CELL_PHONE_CLASS: usize = 67;
const YOLO_CONF_THRESHOLD: f32 = 0.50;

const WHENET_INPUT_SIZE: u32 = 224;
const GAZE_YAW_THRESHOLD_DEG: f32 = 32.0;
const GAZE_PITCH_THRESHOLD_DEG: f32 = 25.0;

/// Paths to optional on-device ONNX models cached in `~/.cobalt/models/`.
#[derive(Debug, Clone, Default)]
pub struct CameraModelsConfig {
    pub face_model_path: Option<PathBuf>,
    pub object_model_path: Option<PathBuf>,
    pub head_pose_model_path: Option<PathBuf>,
}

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
    pub phone_detected: bool,
    pub head_yaw_deg: Option<f32>,
    pub head_pitch_deg: Option<f32>,
    pub gaze_away: bool,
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

/// Pure-Rust YOLOv8n object detector for prohibited devices (cell phones).
pub struct ObjectDetector {
    plan: Arc<TypedSimplePlan>,
}

impl ObjectDetector {
    /// Loads and optimizes a YOLOv8n `.onnx` model from disk.
    pub fn from_onnx_path(path: &Path) -> Result<Self> {
        let model = tract_onnx::onnx()
            .model_for_path(path)
            .with_context(|| format!("failed to load YOLOv8n model from {}", path.display()))?
            .with_input_fact(
                0,
                f32::fact([1, 3, YOLO_INPUT_SIZE as usize, YOLO_INPUT_SIZE as usize]).into(),
            )?
            .into_optimized()?
            .into_runnable()?;
        Ok(Self { plan: model })
    }

    /// Returns `true` if a cell phone is detected above [`YOLO_CONF_THRESHOLD`].
    pub fn detect_phone(&self, rgb: &RgbImage) -> Result<bool> {
        let resized = DynamicImage::ImageRgb8(rgb.clone()).resize_exact(
            YOLO_INPUT_SIZE,
            YOLO_INPUT_SIZE,
            FilterType::Triangle,
        );
        let resized_rgb = resized.to_rgb8();

        let size = YOLO_INPUT_SIZE as usize;
        let plane = size * size;
        let mut chw = vec![0.0_f32; 3 * plane];
        for (idx, pixel) in resized_rgb.pixels().enumerate() {
            chw[idx] = f32::from(pixel[0]) / 255.0;
            chw[plane + idx] = f32::from(pixel[1]) / 255.0;
            chw[2 * plane + idx] = f32::from(pixel[2]) / 255.0;
        }

        let input_tensor: Tensor = Array4::from_shape_vec((1, 3, size, size), chw)?.into();
        let outputs = self.plan.run(tvec!(input_tensor.into()))?;
        let out = outputs[0].to_plain_array_view::<f32>()?;
        let shape = out.shape();
        if shape.len() != 3 {
            return Ok(false);
        }

        // Standard YOLOv8 output is [1, 84, 8400] (channels-first) or [1, 8400, 84].
        let channel_row = 4 + YOLO_CELL_PHONE_CLASS;
        if shape[1] >= 84 && shape[2] > 84 {
            for anchor in 0..shape[2] {
                if out[[0, channel_row, anchor]] >= YOLO_CONF_THRESHOLD {
                    return Ok(true);
                }
            }
        } else if shape[2] >= 84 {
            for anchor in 0..shape[1] {
                if out[[0, anchor, channel_row]] >= YOLO_CONF_THRESHOLD {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

/// Pure-Rust WHENet head-pose estimator returning `(yaw_deg, pitch_deg)`.
pub struct HeadPoseEstimator {
    plan: Arc<TypedSimplePlan>,
}

impl HeadPoseEstimator {
    /// Loads and optimizes a WHENet `.onnx` model from disk.
    pub fn from_onnx_path(path: &Path) -> Result<Self> {
        let model = tract_onnx::onnx()
            .model_for_path(path)
            .with_context(|| format!("failed to load WHENet model from {}", path.display()))?
            .with_input_fact(
                0,
                f32::fact([1, 3, WHENET_INPUT_SIZE as usize, WHENET_INPUT_SIZE as usize]).into(),
            )?
            .into_optimized()?
            .into_runnable()?;
        Ok(Self { plan: model })
    }

    /// Estimates `(yaw_deg, pitch_deg)` for the primary detected face crop.
    pub fn estimate_yaw_pitch(&self, rgb: &RgbImage, face: &FaceBox) -> Result<(f32, f32)> {
        let img_w = rgb.width() as f32;
        let img_h = rgb.height() as f32;
        let bw = (face.x2 - face.x1) * img_w;
        let bh = (face.y2 - face.y1) * img_h;
        let pad_x = bw * 0.15;
        let pad_y = bh * 0.15;

        let cx1 = ((face.x1 * img_w) - pad_x).max(0.0) as u32;
        let cy1 = ((face.y1 * img_h) - pad_y).max(0.0) as u32;
        let cx2 = ((face.x2 * img_w) + pad_x).min(img_w) as u32;
        let cy2 = ((face.y2 * img_h) + pad_y).min(img_h) as u32;

        let crop_w = cx2.saturating_sub(cx1).max(1);
        let crop_h = cy2.saturating_sub(cy1).max(1);
        let cropped = DynamicImage::ImageRgb8(rgb.clone())
            .crop_imm(cx1, cy1, crop_w, crop_h)
            .resize_exact(WHENET_INPUT_SIZE, WHENET_INPUT_SIZE, FilterType::Triangle)
            .to_rgb8();

        let size = WHENET_INPUT_SIZE as usize;
        let plane = size * size;
        let mut chw = vec![0.0_f32; 3 * plane];
        const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
        const STD: [f32; 3] = [0.229, 0.224, 0.225];
        for (idx, pixel) in cropped.pixels().enumerate() {
            chw[idx] = (f32::from(pixel[0]) / 255.0 - MEAN[0]) / STD[0];
            chw[plane + idx] = (f32::from(pixel[1]) / 255.0 - MEAN[1]) / STD[1];
            chw[2 * plane + idx] = (f32::from(pixel[2]) / 255.0 - MEAN[2]) / STD[2];
        }

        let input_tensor: Tensor = Array4::from_shape_vec((1, 3, size, size), chw)?.into();
        let outputs = self.plan.run(tvec!(input_tensor.into()))?;

        if outputs.len() >= 3 {
            let yaw_logits = outputs[0].to_plain_array_view::<f32>()?;
            let pitch_logits = outputs[2].to_plain_array_view::<f32>()?;
            let yaw = decode_whenet_bins(yaw_logits.as_slice().unwrap_or(&[]), -180.0, 3.0);
            let pitch = decode_whenet_bins(pitch_logits.as_slice().unwrap_or(&[]), -99.0, 3.0);
            return Ok((yaw, pitch));
        }
        if let Some(first) = outputs.first() {
            let arr = first.to_plain_array_view::<f32>()?;
            if let Some(slice) = arr.as_slice() {
                if slice.len() >= 2 {
                    return Ok((slice[0], slice[1]));
                }
            }
        }
        Ok((0.0, 0.0))
    }
}

fn decode_whenet_bins(logits: &[f32], start_deg: f32, step_deg: f32) -> f32 {
    if logits.is_empty() {
        return 0.0;
    }
    let max_val = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum_exp = 0.0_f32;
    let mut weighted = 0.0_f32;
    for (idx, &v) in logits.iter().enumerate() {
        let p = (v - max_val).exp();
        sum_exp += p;
        weighted += p * (start_deg + idx as f32 * step_deg);
    }
    if sum_exp > 0.0 {
        weighted / sum_exp
    } else {
        0.0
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

/// Handle to a running background webcam capture + ONNX inference worker.
pub struct CameraProctorHandle {
    stop_flag: Arc<AtomicBool>,
    rx: mpsc::Receiver<CameraSample>,
}

impl CameraProctorHandle {
    /// Spawns a background camera polling thread.
    pub fn start(
        models: CameraModelsConfig,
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
                    models,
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
    models: CameraModelsConfig,
    poll_interval: Duration,
    heartbeat_interval: Duration,
) {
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
            phone_detected: false,
            head_yaw_deg: None,
            head_pitch_deg: None,
            gaze_away: false,
            camera_available: false,
            permission_granted: false,
            jpeg_bytes: None,
            sha256_hex: None,
            error: Some("Camera permission denied or unavailable.".to_string()),
        });
        return;
    }

    let mut face_detector = None;
    let mut object_detector = None;
    let mut head_pose_estimator = None;

    let requested =
        RequestedFormat::new::<RgbFormat>(RequestedFormatType::AbsoluteHighestFrameRate);
    let mut camera = match Camera::new(CameraIndex::Index(0), requested).or_else(|_| {
        Camera::new(
            CameraIndex::Index(0),
            RequestedFormat::new::<RgbFormat>(RequestedFormatType::None),
        )
    }) {
        Ok(cam) => cam,
        Err(err) => {
            let _ = tx.send(CameraSample {
                captured_at: Utc::now(),
                face_count: 0,
                phone_detected: false,
                head_yaw_deg: None,
                head_pitch_deg: None,
                gaze_away: false,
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
            phone_detected: false,
            head_yaw_deg: None,
            head_pitch_deg: None,
            gaze_away: false,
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

        // Lazy-load models once background downloads finish caching on disk.
        if face_detector.is_none() {
            if let Some(p) = models.face_model_path.as_deref().filter(|p| p.is_file()) {
                face_detector = FaceDetector::from_onnx_path(p).ok();
            }
        }
        if object_detector.is_none() {
            if let Some(p) = models.object_model_path.as_deref().filter(|p| p.is_file()) {
                object_detector = ObjectDetector::from_onnx_path(p).ok();
            }
        }
        if head_pose_estimator.is_none() {
            if let Some(p) = models
                .head_pose_model_path
                .as_deref()
                .filter(|p| p.is_file())
            {
                head_pose_estimator = HeadPoseEstimator::from_onnx_path(p).ok();
            }
        }

        match camera.frame().and_then(|f| f.decode_image::<RgbFormat>()) {
            Ok(rgb) => {
                let faces = match &face_detector {
                    Some(det) => det.detect(&rgb).unwrap_or_default(),
                    None => Vec::new(),
                };
                let face_count = if face_detector.is_some() {
                    faces.len()
                } else {
                    1
                };
                let phone_detected = match &object_detector {
                    Some(obj) => obj.detect_phone(&rgb).unwrap_or(false),
                    None => false,
                };
                let (head_yaw_deg, head_pitch_deg) = match (&head_pose_estimator, faces.first()) {
                    (Some(pose), Some(primary_face)) => pose
                        .estimate_yaw_pitch(&rgb, primary_face)
                        .map(|(y, p)| (Some(y), Some(p)))
                        .unwrap_or((None, None)),
                    _ => (None, None),
                };
                let gaze_away = head_yaw_deg.is_some_and(|y| y.abs() > GAZE_YAW_THRESHOLD_DEG)
                    || head_pitch_deg.is_some_and(|p| p.abs() > GAZE_PITCH_THRESHOLD_DEG);

                let is_anomaly = face_count != 1 || phone_detected || gaze_away;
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
                    phone_detected,
                    head_yaw_deg,
                    head_pitch_deg,
                    gaze_away,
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
                    phone_detected: false,
                    head_yaw_deg: None,
                    head_pitch_deg: None,
                    gaze_away: false,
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
