//! Native OS application icon installation.
//!
//! Ensures the Cobalt periodic-tile logo appears as the Dock / app-switcher
//! icon even when running unbundled via `cargo run -p cobalt-app`.

#[cfg(target_os = "macos")]
const COBALT_ICON_PNG: &[u8] = include_bytes!("../assets/cobalt-icon-512.png");

/// Installs the Cobalt periodic-tile icon on the running native application.
pub fn install_app_icon() {
    #[cfg(target_os = "macos")]
    {
        use objc2::{AnyThread, MainThreadMarker};
        use objc2_app_kit::{NSApplication, NSImage};
        use objc2_foundation::NSData;

        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let data = NSData::with_bytes(COBALT_ICON_PNG);
        if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
            let app = NSApplication::sharedApplication(mtm);
            // SAFETY: `image` is a valid NSImage initialized from embedded PNG bytes on the main thread.
            unsafe {
                app.setApplicationIconImage(Some(&image));
            }
        }
    }
}
