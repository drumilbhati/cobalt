//! Opt-in cross-platform proctoring provider and anomaly detector.
//!
//! Disabled by default; activated only after explicit candidate consent
//! (`ProctorConsentRecord`) in B2B assessments or optional B2C self-proctoring.

use std::collections::HashMap;
use std::io::Cursor;

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use cobalt_protocol::{
    ProctorAnomaly, ProctorAnomalyKind, ProctorAnomalySeverity, ProctorConfig,
    ProctorConsentRecord, ProctorPermissionStatus, ProctorSample,
};
use image::imageops::FilterType;
use image::ImageFormat;
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub mod camera;
#[cfg(target_os = "macos")]
mod darwin;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "windows")]
mod windows;

/// Captured downscaled low-FPS screenshot ready for Neon/MinIO upload.
#[derive(Debug, Clone)]
pub struct CapturedScreenshot {
    pub mime_type: String,
    pub bytes: Vec<u8>,
    pub sha256_hex: String,
}

/// OS-specific proctoring telemetry & capture interface.
pub trait ProctorProvider: Send + Sync + 'static {
    fn permission_status(&self) -> ProctorPermissionStatus;
    fn request_screen_permission(&self) -> ProctorPermissionStatus;
    fn sample_metadata(&self) -> Result<ProctorSample>;
    fn capture_screenshot(&self) -> Result<Option<CapturedScreenshot>>;
}

/// Returns the default OS-native [`ProctorProvider`] for the current platform.
pub fn default_proctor_provider() -> Box<dyn ProctorProvider> {
    #[cfg(target_os = "macos")]
    {
        Box::new(darwin::DarwinProctorProvider)
    }
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsProctorProvider)
    }
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::LinuxProctorProvider)
    }
}

const DISALLOWED_PROCESS_KEYWORDS: &[&str] = &[
    "teamviewer",
    "anydesk",
    "vncviewer",
    "realvnc",
    "rustdesk",
    "parsec",
];

/// Stateful proctoring session engine that evaluates OS metadata samples against
/// policy rules, deduplicates repeated anomalies, and enforces explicit consent.
pub struct ProctorEngine {
    workspace_id: Uuid,
    config: ProctorConfig,
    consent: Option<ProctorConsentRecord>,
    samples: Vec<ProctorSample>,
    anomalies: Vec<ProctorAnomaly>,
    consecutive_unfocused: u32,
    consecutive_no_face: u32,
    consecutive_multi_face: u32,
    consecutive_phone: u32,
    consecutive_gaze_away: u32,
    last_flagged_at: HashMap<&'static str, DateTime<Utc>>,
}

impl ProctorEngine {
    pub fn new(workspace_id: Uuid, config: ProctorConfig, consent: ProctorConsentRecord) -> Self {
        Self {
            workspace_id,
            config,
            consent: Some(consent),
            samples: Vec::new(),
            anomalies: Vec::new(),
            consecutive_unfocused: 0,
            consecutive_no_face: 0,
            consecutive_multi_face: 0,
            consecutive_phone: 0,
            consecutive_gaze_away: 0,
            last_flagged_at: HashMap::new(),
        }
    }

    pub fn is_active(&self) -> bool {
        self.config.enabled && self.consent.as_ref().is_some_and(|c| c.consented)
    }

    pub fn workspace_id(&self) -> Uuid {
        self.workspace_id
    }

    pub fn config(&self) -> &ProctorConfig {
        &self.config
    }

    pub fn consent(&self) -> Option<&ProctorConsentRecord> {
        self.consent.as_ref()
    }

    pub fn samples(&self) -> &[ProctorSample] {
        &self.samples
    }

    pub fn anomalies(&self) -> &[ProctorAnomaly] {
        &self.anomalies
    }

    /// Evaluates one OS metadata sample and returns any newly triggered anomalies.
    pub fn record_sample(
        &mut self,
        sample: ProctorSample,
        screen_recording_granted: bool,
    ) -> Vec<ProctorAnomaly> {
        if !self.is_active() {
            return Vec::new();
        }
        self.samples.push(sample.clone());

        let mut emitted = Vec::new();

        if sample.display_count > self.config.max_allowed_displays {
            if let Some(a) = self.maybe_emit(
                "multi_display",
                ProctorAnomalyKind::MultiDisplay,
                ProctorAnomalySeverity::Warning,
                format!(
                    "Detected {} active displays (limit: {}).",
                    sample.display_count, self.config.max_allowed_displays
                ),
                &sample,
            ) {
                emitted.push(a);
            }
        }

        if sample.cobalt_in_focus {
            self.consecutive_unfocused = 0;
        } else {
            self.consecutive_unfocused += 1;
            if self.consecutive_unfocused >= 2 {
                let target = if sample.active_app.trim().is_empty() {
                    "another application".to_string()
                } else {
                    sample.active_app.clone()
                };
                if let Some(a) = self.maybe_emit(
                    "external_focus",
                    ProctorAnomalyKind::ExternalWindowFocus,
                    ProctorAnomalySeverity::Warning,
                    format!("Cobalt lost window focus to `{target}`."),
                    &sample,
                ) {
                    emitted.push(a);
                }
            }
        }

        if self.config.flag_disallowed_processes {
            if let Some(proc_name) = sample.running_processes.iter().find(|p| {
                let lower = p.to_ascii_lowercase();
                DISALLOWED_PROCESS_KEYWORDS
                    .iter()
                    .any(|kw| lower.contains(kw))
            }) {
                if let Some(a) = self.maybe_emit(
                    "disallowed_process",
                    ProctorAnomalyKind::DisallowedProcess,
                    ProctorAnomalySeverity::Flag,
                    format!("Flagged background process detected: `{proc_name}`."),
                    &sample,
                ) {
                    emitted.push(a);
                }
            }
        }

        if self.config.capture_screenshots
            && self
                .consent
                .as_ref()
                .is_some_and(|c| c.screen_recording_granted)
            && !screen_recording_granted
        {
            if let Some(a) = self.maybe_emit(
                "permission_revoked",
                ProctorAnomalyKind::CapturePermissionRevoked,
                ProctorAnomalySeverity::Flag,
                "Screen Recording permission was revoked during the session.".to_string(),
                &sample,
            ) {
                emitted.push(a);
            }
        }

        emitted
    }

    /// Evaluates one low-FPS camera observation using temporal smoothing
    /// (requires 2 consecutive ticks before flagging) and returns any new anomalies.
    pub fn record_camera_sample(
        &mut self,
        cam: &camera::CameraSample,
        latest_os_sample: Option<&ProctorSample>,
    ) -> Vec<ProctorAnomaly> {
        if !self.is_active() || !self.config.capture_camera {
            return Vec::new();
        }

        let synthetic_sample = latest_os_sample.cloned().unwrap_or_else(|| ProctorSample {
            captured_at: cam.captured_at,
            active_app: "Webcam".to_string(),
            active_window_title: "Camera Proctor".to_string(),
            display_count: 1,
            running_processes: Vec::new(),
            cobalt_in_focus: true,
        });
        let mut sample_for_event = synthetic_sample;
        sample_for_event.captured_at = cam.captured_at;

        let mut emitted = Vec::new();

        if !cam.permission_granted {
            if let Some(a) = self.maybe_emit(
                "camera_permission_revoked",
                ProctorAnomalyKind::CameraPermissionRevoked,
                ProctorAnomalySeverity::Flag,
                cam.error
                    .clone()
                    .unwrap_or_else(|| "Camera permission denied or revoked.".to_string()),
                &sample_for_event,
            ) {
                emitted.push(a);
            }
            return emitted;
        }

        if !cam.camera_available {
            return emitted;
        }

        if cam.face_count == 0 {
            self.consecutive_no_face += 1;
            self.consecutive_multi_face = 0;
            if self.consecutive_no_face >= 2 {
                if let Some(a) = self.maybe_emit(
                    "no_face_detected",
                    ProctorAnomalyKind::NoFaceDetected,
                    ProctorAnomalySeverity::Warning,
                    format!(
                        "No face detected in webcam for {} consecutive checks.",
                        self.consecutive_no_face
                    ),
                    &sample_for_event,
                ) {
                    emitted.push(a);
                }
            }
        } else if cam.face_count >= 2 {
            self.consecutive_multi_face += 1;
            self.consecutive_no_face = 0;
            if self.consecutive_multi_face >= 2 {
                if let Some(a) = self.maybe_emit(
                    "multiple_faces",
                    ProctorAnomalyKind::MultipleFaces,
                    ProctorAnomalySeverity::Flag,
                    format!("Multiple faces ({}) detected in webcam.", cam.face_count),
                    &sample_for_event,
                ) {
                    emitted.push(a);
                }
            }
        } else {
            self.consecutive_no_face = 0;
            self.consecutive_multi_face = 0;
        }

        if cam.phone_detected {
            self.consecutive_phone += 1;
            if self.consecutive_phone >= 2 {
                if let Some(a) = self.maybe_emit(
                    "phone_detected",
                    ProctorAnomalyKind::PhoneDetected,
                    ProctorAnomalySeverity::Flag,
                    "Prohibited mobile device detected in webcam frame.".to_string(),
                    &sample_for_event,
                ) {
                    emitted.push(a);
                }
            }
        } else {
            self.consecutive_phone = 0;
        }

        if cam.gaze_away {
            self.consecutive_gaze_away += 1;
            if self.consecutive_gaze_away >= 2 {
                let severity = if sample_for_event.cobalt_in_focus {
                    ProctorAnomalySeverity::Warning
                } else {
                    ProctorAnomalySeverity::Flag
                };
                let angle_note = match (cam.head_yaw_deg, cam.head_pitch_deg) {
                    (Some(y), Some(p)) => format!(" (yaw {y:.0}°, pitch {p:.0}°)"),
                    _ => String::new(),
                };
                if let Some(a) = self.maybe_emit(
                    "sustained_gaze_away",
                    ProctorAnomalyKind::SustainedGazeAway,
                    severity,
                    format!(
                        "Sustained off-screen head pose detected for {} checks{angle_note}.",
                        self.consecutive_gaze_away
                    ),
                    &sample_for_event,
                ) {
                    emitted.push(a);
                }
            }
        } else {
            self.consecutive_gaze_away = 0;
        }

        emitted
    }

    fn maybe_emit(
        &mut self,
        dedupe_key: &'static str,
        kind: ProctorAnomalyKind,
        severity: ProctorAnomalySeverity,
        message: String,
        sample: &ProctorSample,
    ) -> Option<ProctorAnomaly> {
        let now = sample.captured_at;
        if let Some(prev) = self.last_flagged_at.get(dedupe_key) {
            if now.signed_duration_since(*prev) < Duration::seconds(30) {
                return None;
            }
        }
        self.last_flagged_at.insert(dedupe_key, now);
        let anomaly = ProctorAnomaly {
            id: Uuid::new_v4(),
            detected_at: now,
            kind,
            severity,
            message,
            sample: sample.clone(),
        };
        self.anomalies.push(anomaly.clone());
        Some(anomaly)
    }
}

/// Downscales an encoded image (PNG/JPEG/BMP) to <= 1280px wide JPEG for compact upload.
pub(crate) fn encode_downscaled_jpeg(raw_image_bytes: &[u8]) -> Result<CapturedScreenshot> {
    let img = image::load_from_memory(raw_image_bytes)?;
    let resized = if img.width() > 1280 {
        let new_h = ((img.height() as f64) * (1280.0 / img.width() as f64)).round() as u32;
        img.resize(1280, new_h.max(1), FilterType::Triangle)
    } else {
        img
    };

    let mut out = Cursor::new(Vec::new());
    resized.to_rgb8().write_to(&mut out, ImageFormat::Jpeg)?;
    let bytes = out.into_inner();
    let sha256_hex = hex::encode(Sha256::digest(&bytes));
    Ok(CapturedScreenshot {
        mime_type: "image/jpeg".to_string(),
        bytes,
        sha256_hex,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cobalt_protocol::SessionMode;

    fn sample_with(
        offset_secs: i64,
        display_count: u32,
        cobalt_in_focus: bool,
        procs: &[&str],
    ) -> ProctorSample {
        ProctorSample {
            captured_at: DateTime::from_timestamp(1_700_000_000 + offset_secs, 0).unwrap(),
            active_app: if cobalt_in_focus {
                "Cobalt".into()
            } else {
                "Brave Browser".into()
            },
            active_window_title: "Cobalt".into(),
            display_count,
            running_processes: procs.iter().map(|s| (*s).to_string()).collect(),
            cobalt_in_focus,
        }
    }

    #[test]
    fn evaluates_anomalies_and_deduplicates_within_cooldown() {
        let mut engine = ProctorEngine::new(
            Uuid::new_v4(),
            ProctorConfig {
                enabled: true,
                poll_interval_secs: 5,
                snapshot_interval_secs: 30,
                max_allowed_displays: 1,
                flag_disallowed_processes: true,
                capture_screenshots: true,
                capture_camera: false,
            },
            ProctorConsentRecord {
                consented: true,
                consented_at: Utc::now(),
                mode: SessionMode::B2bAssessment,
                capture_screenshots: true,
                screen_recording_granted: true,
                capture_camera: false,
                camera_permission_granted: false,
            },
        );

        // Single unfocused poll does not trigger immediately; 2 displays triggers warning.
        let first = engine.record_sample(sample_with(0, 2, false, &["cobalt-app"]), true);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].kind, ProctorAnomalyKind::MultiDisplay);

        // Second consecutive unfocused poll triggers ExternalWindowFocus; MultiDisplay is within 30s cooldown.
        let second = engine.record_sample(sample_with(5, 2, false, &["anydesk"]), true);
        assert_eq!(second.len(), 2);
        assert!(second
            .iter()
            .any(|a| a.kind == ProctorAnomalyKind::ExternalWindowFocus));
        assert!(second
            .iter()
            .any(|a| a.kind == ProctorAnomalyKind::DisallowedProcess));
    }

    #[test]
    fn encodes_and_hashes_screenshot_bytes() {
        let img = image::RgbImage::from_pixel(1600, 900, image::Rgb([14, 16, 21]));
        let mut png_buf = Cursor::new(Vec::new());
        img.write_to(&mut png_buf, ImageFormat::Png).unwrap();
        let shot = encode_downscaled_jpeg(&png_buf.into_inner()).unwrap();
        assert_eq!(shot.mime_type, "image/jpeg");
        assert!(!shot.bytes.is_empty());
        assert_eq!(shot.sha256_hex.len(), 64);
    }

    #[test]
    fn evaluates_camera_anomalies_with_temporal_debounce() {
        let mut engine = ProctorEngine::new(
            Uuid::new_v4(),
            ProctorConfig {
                enabled: true,
                capture_camera: true,
                ..ProctorConfig::default()
            },
            ProctorConsentRecord {
                consented: true,
                consented_at: Utc::now(),
                mode: SessionMode::B2bAssessment,
                capture_screenshots: true,
                screen_recording_granted: true,
                capture_camera: true,
                camera_permission_granted: true,
            },
        );

        let cam_tick =
            |offset_secs: i64, face_count: usize, phone_detected: bool, gaze_away: bool| {
                camera::CameraSample {
                    captured_at: Utc::now() + Duration::seconds(offset_secs),
                    face_count,
                    phone_detected,
                    head_yaw_deg: if gaze_away { Some(42.0) } else { Some(0.0) },
                    head_pitch_deg: Some(0.0),
                    gaze_away,
                    camera_available: true,
                    permission_granted: true,
                    jpeg_bytes: None,
                    sha256_hex: None,
                    error: None,
                }
            };

        // First missing-face tick is debounced.
        assert!(engine
            .record_camera_sample(&cam_tick(0, 0, false, false), None)
            .is_empty());
        // Second consecutive missing-face tick triggers NoFaceDetected.
        let second = engine.record_camera_sample(&cam_tick(3, 0, false, false), None);
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].kind, ProctorAnomalyKind::NoFaceDetected);

        // First multi-face tick is debounced; second triggers MultipleFaces.
        assert!(engine
            .record_camera_sample(&cam_tick(6, 2, false, false), None)
            .is_empty());
        let fourth = engine.record_camera_sample(&cam_tick(9, 2, false, false), None);
        assert_eq!(fourth.len(), 1);
        assert_eq!(fourth[0].kind, ProctorAnomalyKind::MultipleFaces);

        // Phone + gaze-away debounced on 1st tick, flagged on 2nd consecutive tick.
        assert!(engine
            .record_camera_sample(&cam_tick(12, 1, true, true), None)
            .is_empty());
        let sixth = engine.record_camera_sample(&cam_tick(15, 1, true, true), None);
        assert_eq!(sixth.len(), 2);
        assert!(sixth
            .iter()
            .any(|a| a.kind == ProctorAnomalyKind::PhoneDetected));
        assert!(sixth
            .iter()
            .any(|a| a.kind == ProctorAnomalyKind::SustainedGazeAway));
    }
}
