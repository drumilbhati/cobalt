use std::process::Command;

use anyhow::Result;
use chrono::Utc;
use cobalt_protocol::{ProctorPermissionStatus, ProctorSample};

use crate::{encode_downscaled_jpeg, CapturedScreenshot, ProctorProvider};

#[link(name = "user32")]
unsafe extern "system" {
    fn GetForegroundWindow() -> isize;
    fn GetWindowTextW(hwnd: isize, lp_string: *mut u16, n_max_count: i32) -> i32;
    fn GetSystemMetrics(n_index: i32) -> i32;
}

const SM_CMONITORS: i32 = 80;

pub struct WindowsProctorProvider;

impl ProctorProvider for WindowsProctorProvider {
    fn permission_status(&self) -> ProctorPermissionStatus {
        ProctorPermissionStatus {
            screen_recording_granted: true,
            camera_permission_granted: true,
            can_prompt: false,
            platform_note: "Windows desktop capture active.".to_string(),
        }
    }

    fn request_screen_permission(&self) -> ProctorPermissionStatus {
        self.permission_status()
    }

    fn sample_metadata(&self) -> Result<ProctorSample> {
        // SAFETY: Win32 GetSystemMetrics(SM_CMONITORS) is safe with no pointers.
        let monitors = unsafe { GetSystemMetrics(SM_CMONITORS) }.max(1) as u32;
        let title = active_window_title();
        let cobalt_in_focus = title.to_ascii_lowercase().contains("cobalt");

        Ok(ProctorSample {
            captured_at: Utc::now(),
            active_app: title.clone(),
            active_window_title: title,
            display_count: monitors,
            running_processes: running_process_names(),
            cobalt_in_focus,
        })
    }

    fn capture_screenshot(&self) -> Result<Option<CapturedScreenshot>> {
        let tmp = tempfile::Builder::new().suffix(".png").tempfile()?;
        let path_str = tmp.path().to_string_lossy().replace('\'', "''");
        let ps_script = format!(
            "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
             $b=[System.Windows.Forms.SystemInformation]::VirtualScreen; \
             $bmp=New-Object System.Drawing.Bitmap $b.Width,$b.Height; \
             $g=[System.Drawing.Graphics]::FromImage($bmp); \
             $g.CopyFromScreen($b.Left,$b.Top,0,0,$bmp.Size); \
             $bmp.Save('{path_str}',[System.Drawing.Imaging.ImageFormat]::Png); \
             $g.Dispose();$bmp.Dispose()"
        );
        let status = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps_script])
            .status()?;
        if !status.success() {
            return Ok(None);
        }
        let raw = std::fs::read(tmp.path())?;
        if raw.is_empty() {
            return Ok(None);
        }
        Ok(Some(encode_downscaled_jpeg(&raw)?))
    }
}

fn active_window_title() -> String {
    // SAFETY: Win32 GetForegroundWindow + GetWindowTextW into a fixed UTF-16 buffer.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd == 0 {
            return "Unknown".to_string();
        }
        let mut buf = [0u16; 512];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len <= 0 {
            return "Unknown".to_string();
        }
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

fn running_process_names() -> Vec<String> {
    let Ok(out) = Command::new("tasklist")
        .args(["/FO", "CSV", "/NH"])
        .output()
    else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some(first) = line.split(',').next() {
            let clean = first.trim().trim_matches('"').to_string();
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
