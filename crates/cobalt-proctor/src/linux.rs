use std::process::Command;

use anyhow::Result;
use chrono::Utc;
use cobalt_protocol::{ProctorPermissionStatus, ProctorSample};

use crate::{encode_downscaled_jpeg, CapturedScreenshot, ProctorProvider};

pub struct LinuxProctorProvider;

impl ProctorProvider for LinuxProctorProvider {
    fn permission_status(&self) -> ProctorPermissionStatus {
        ProctorPermissionStatus {
            screen_recording_granted: true,
            camera_permission_granted: true,
            can_prompt: false,
            platform_note: "Linux desktop capture uses grim (Wayland) or scrot/import (X11)."
                .to_string(),
        }
    }

    fn request_screen_permission(&self) -> ProctorPermissionStatus {
        self.permission_status()
    }

    fn sample_metadata(&self) -> Result<ProctorSample> {
        let title = active_window_title();
        let cobalt_in_focus = title.to_ascii_lowercase().contains("cobalt");

        Ok(ProctorSample {
            captured_at: Utc::now(),
            active_app: title.clone(),
            active_window_title: title,
            display_count: active_display_count(),
            running_processes: running_process_names(),
            cobalt_in_focus,
        })
    }

    fn capture_screenshot(&self) -> Result<Option<CapturedScreenshot>> {
        let tmp = tempfile::Builder::new().suffix(".png").tempfile()?;
        let ok = try_cmd("grim", &[tmp.path().to_string_lossy().as_ref()])
            || try_cmd("scrot", &[tmp.path().to_string_lossy().as_ref()])
            || try_cmd(
                "import",
                &["-window", "root", tmp.path().to_string_lossy().as_ref()],
            );
        if !ok {
            return Ok(None);
        }
        let raw = std::fs::read(tmp.path())?;
        if raw.is_empty() {
            return Ok(None);
        }
        Ok(Some(encode_downscaled_jpeg(&raw)?))
    }
}

fn try_cmd(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .status()
        .is_ok_and(|s| s.success())
}

fn active_display_count() -> u32 {
    let Ok(out) = Command::new("xrandr").arg("--listmonitors").output() else {
        return 1;
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    if let Some(first) = stdout.lines().next() {
        if let Some((_, rhs)) = first.split_once(':') {
            if let Ok(n) = rhs.trim().parse::<u32>() {
                return n.max(1);
            }
        }
    }
    1
}

fn active_window_title() -> String {
    if let Ok(out) = Command::new("xdotool")
        .args(["getactivewindow", "getwindowname"])
        .output()
    {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return s;
            }
        }
    }
    "Unknown".to_string()
}

fn running_process_names() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let pid_str = file_name.to_string_lossy();
        if !pid_str.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if let Ok(comm) = std::fs::read_to_string(entry.path().join("comm")) {
            let clean = comm.trim().to_string();
            if !clean.is_empty() && !names.contains(&clean) {
                names.push(clean);
            }
        }
        if names.len() >= 120 {
            break;
        }
    }
    names
}
