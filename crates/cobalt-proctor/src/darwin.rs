use std::process::Command;

use anyhow::Result;
use chrono::Utc;
use cobalt_protocol::{ProctorPermissionStatus, ProctorSample};

use crate::{encode_downscaled_jpeg, CapturedScreenshot, ProctorProvider};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn CGGetActiveDisplayList(
        max_displays: u32,
        active_displays: *mut u32,
        display_count: *mut u32,
    ) -> i32;
}

pub struct DarwinProctorProvider;

impl ProctorProvider for DarwinProctorProvider {
    fn permission_status(&self) -> ProctorPermissionStatus {
        // SAFETY: CoreGraphics C API with no pointer arguments.
        let granted = unsafe { CGPreflightScreenCaptureAccess() };
        ProctorPermissionStatus {
            screen_recording_granted: granted,
            can_prompt: true,
            platform_note: if granted {
                "macOS Screen Recording access granted.".to_string()
            } else {
                "macOS Screen Recording permission is required for periodic low-FPS snapshots."
                    .to_string()
            },
        }
    }

    fn request_screen_permission(&self) -> ProctorPermissionStatus {
        // SAFETY: CoreGraphics C API prompting/checking TCC screen recording consent.
        let granted = unsafe { CGRequestScreenCaptureAccess() };
        ProctorPermissionStatus {
            screen_recording_granted: granted,
            can_prompt: true,
            platform_note: if granted {
                "macOS Screen Recording access granted.".to_string()
            } else {
                "Enable Cobalt in System Settings -> Privacy & Security -> Screen Recording."
                    .to_string()
            },
        }
    }

    fn sample_metadata(&self) -> Result<ProctorSample> {
        let display_count = active_display_count();
        let active_app = frontmost_app_name();
        let cobalt_in_focus = active_app.to_ascii_lowercase().contains("cobalt");
        let running_processes = running_process_names();

        Ok(ProctorSample {
            captured_at: Utc::now(),
            active_app: active_app.clone(),
            active_window_title: active_app,
            display_count,
            running_processes,
            cobalt_in_focus,
        })
    }

    fn capture_screenshot(&self) -> Result<Option<CapturedScreenshot>> {
        // SAFETY: CoreGraphics preflight check.
        if unsafe { !CGPreflightScreenCaptureAccess() } {
            return Ok(None);
        }

        let tmp = tempfile::Builder::new().suffix(".jpg").tempfile()?;
        let status = Command::new("/usr/sbin/screencapture")
            .args(["-x", "-t", "jpg", "-C"])
            .arg(tmp.path())
            .status()?;
        if !status.success() {
            return Ok(None);
        }
        let raw = std::fs::read(tmp.path())?;
        if raw.is_empty() {
            return Ok(None);
        }
        let shot = encode_downscaled_jpeg(&raw)?;
        Ok(Some(shot))
    }
}

fn active_display_count() -> u32 {
    let mut count: u32 = 0;
    // SAFETY: Passing null array pointer queries active display count only.
    let err = unsafe { CGGetActiveDisplayList(0, std::ptr::null_mut(), &mut count) };
    if err == 0 && count > 0 {
        count
    } else {
        1
    }
}

fn frontmost_app_name() -> String {
    let Ok(out) = Command::new("/usr/bin/lsappinfo")
        .args(["info", "-only", "name", "-app", "front"])
        .output()
    else {
        return "Unknown".to_string();
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    // Output format: `"LSDisplayName"="Cobalt"`
    if let Some((_, rhs)) = stdout.split_once('=') {
        let trimmed = rhs.trim().trim_matches('"');
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "Unknown".to_string()
}

fn running_process_names() -> Vec<String> {
    let Ok(out) = Command::new("/bin/ps").args(["-eo", "comm="]).output() else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let base = line
            .trim()
            .rsplit('/')
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if !base.is_empty() && !names.contains(&base) {
            names.push(base);
        }
        if names.len() >= 120 {
            break;
        }
    }
    names
}
