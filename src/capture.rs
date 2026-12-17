//! Captures an area of the screen with the system's own screenshot tool, so a QR code
//! shown on screen can be scanned without saving an image first.
//!
//! - Windows opens the Snipping Tool overlay and reads the snip from the clipboard.
//! - macOS runs the built-in `screencapture` area selection and reads the clipboard.
//! - Linux asks the desktop's screenshot portal, which works on GNOME, KDE and others.
//!
//! An empty error means the person cancelled, which needs no message.

use std::sync::atomic::AtomicBool;

use image::DynamicImage;

/// Whether the app should get out of the way while the area is chosen. On Wayland a
/// minimized window can't be restored by the app, and the portal shows its own dialog.
pub const HIDES_WINDOW: bool = cfg!(any(windows, target_os = "macos"));

pub fn capture_area(cancelled: &AtomicBool) -> Result<DynamicImage, String> {
    platform::capture_area(cancelled)
}

/// Reads a snip the system tool put on the clipboard, then clears it, since it may show
/// a setup key.
#[cfg(any(windows, target_os = "macos"))]
mod clipboard {
    use std::hash::{DefaultHasher, Hash, Hasher};

    use image::{DynamicImage, RgbaImage};

    pub struct Snip {
        clipboard: arboard::Clipboard,
        before: Option<u64>,
    }

    fn fingerprint(image: &arboard::ImageData) -> u64 {
        let mut hasher = DefaultHasher::new();
        (image.width, image.height).hash(&mut hasher);
        image.bytes.hash(&mut hasher);
        hasher.finish()
    }

    impl Snip {
        /// Notes the image already on the clipboard, so an old one isn't scanned.
        pub fn start() -> Result<Self, String> {
            let mut clipboard =
                arboard::Clipboard::new().map_err(|_| "Could not open the clipboard.")?;
            let before = clipboard.get_image().ok().map(|i| fingerprint(&i));
            Ok(Self { clipboard, before })
        }

        /// The new image on the clipboard, if one arrived.
        pub fn take(&mut self) -> Option<DynamicImage> {
            let image = self.clipboard.get_image().ok()?;
            if Some(fingerprint(&image)) == self.before {
                return None;
            }
            let _ = self.clipboard.clear();
            let pixels = RgbaImage::from_raw(
                image.width as u32,
                image.height as u32,
                image.bytes.into_owned(),
            )?;
            Some(DynamicImage::ImageRgba8(pixels))
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use image::DynamicImage;

    use super::clipboard::Snip;

    pub fn capture_area(cancelled: &AtomicBool) -> Result<DynamicImage, String> {
        let mut snip = Snip::start()?;
        // The Snipping Tool's overlay copies the chosen area to the clipboard.
        Command::new(crate::update::windows_program("explorer.exe"))
            .arg("ms-screenclip:")
            .spawn()
            .map_err(|_| "Could not start the Snipping Tool.")?;
        let started = Instant::now();
        // The overlay gives no signal when it is dismissed, so wait a while for a snip.
        while started.elapsed() < Duration::from_secs(120) {
            if cancelled.load(Ordering::Relaxed) {
                return Err(String::new());
            }
            std::thread::sleep(Duration::from_millis(300));
            if let Some(image) = snip.take() {
                return Ok(image);
            }
        }
        Err("No area was captured. Try again.".into())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::process::Command;
    use std::sync::atomic::AtomicBool;

    use image::DynamicImage;

    use super::clipboard::Snip;

    pub fn capture_area(_cancelled: &AtomicBool) -> Result<DynamicImage, String> {
        let mut snip = Snip::start()?;
        // -i lets the person select an area, -c copies it, -x skips the shutter sound.
        Command::new("/usr/sbin/screencapture")
            .args(["-i", "-c", "-x"])
            .status()
            .map_err(|_| "Could not start screen capture.")?;
        // Pressing Escape leaves the clipboard unchanged.
        snip.take().ok_or_else(String::new)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use std::collections::HashMap;
    use std::sync::atomic::AtomicBool;

    use image::DynamicImage;
    use zbus::blocking::{Connection, MessageIterator};
    use zbus::zvariant::{OwnedValue, Value};

    const UNAVAILABLE: &str =
        "Screen capture isn't available on this desktop. Import a QR image instead.";

    pub fn capture_area(_cancelled: &AtomicBool) -> Result<DynamicImage, String> {
        let path = portal_screenshot().map_err(|error| match error {
            Some(message) => message,
            None => UNAVAILABLE.to_owned(),
        })?;
        let bytes = std::fs::read(&path);
        // The portal saved the capture for this scan only; it may show a setup key.
        let _ = std::fs::remove_file(&path);
        let bytes = bytes.map_err(|_| "Could not read the screen capture.")?;
        image::load_from_memory(&bytes).map_err(|_| "Could not read the screen capture.".into())
    }

    /// Asks the desktop for an interactive screenshot and returns the file it saved.
    /// `Err(None)` means the portal isn't available.
    fn portal_screenshot() -> Result<std::path::PathBuf, Option<String>> {
        let connection = Connection::session().map_err(|_| None)?;
        let sender = connection
            .unique_name()
            .ok_or(None)?
            .trim_start_matches(':')
            .replace('.', "_");
        let token = format!("portable_authenticator_{}", std::process::id());
        let request = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");

        // Listen for the answer before asking, so it can't be missed.
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.freedesktop.portal.Request")
            .and_then(|b| b.member("Response"))
            .and_then(|b| b.path(request.as_str()))
            .map_err(|_| None)?
            .build();
        let mut responses =
            MessageIterator::for_match_rule(rule, &connection, Some(1)).map_err(|_| None)?;

        let mut options: HashMap<&str, Value> = HashMap::new();
        options.insert("handle_token", Value::from(token.as_str()));
        options.insert("interactive", Value::from(true));
        options.insert("modal", Value::from(true));
        connection
            .call_method(
                Some("org.freedesktop.portal.Desktop"),
                "/org/freedesktop/portal/desktop",
                Some("org.freedesktop.portal.Screenshot"),
                "Screenshot",
                &("", options),
            )
            .map_err(|_| None)?;

        let message = responses.next().ok_or(None)?.map_err(|_| None)?;
        let (code, results): (u32, HashMap<String, OwnedValue>) =
            message.body().deserialize().map_err(|_| None)?;
        if code != 0 {
            return Err(Some(String::new()));
        }
        let uri: String = results
            .get("uri")
            .and_then(|value| String::try_from(value.clone()).ok())
            .ok_or(None)?;
        let path = uri
            .strip_prefix("file://")
            .ok_or(Some("Could not read the screen capture.".to_owned()))?;
        Ok(percent_decode(path).into())
    }

    fn percent_decode(text: &str) -> String {
        let bytes = text.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%'
                && let Some(byte) = text
                    .get(i + 1..i + 3)
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            {
                out.push(byte);
                i += 3;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn decodes_portal_paths() {
            assert_eq!(
                super::percent_decode("/home/me/Pictures/Screenshot%20from%202026.png"),
                "/home/me/Pictures/Screenshot from 2026.png"
            );
            assert_eq!(super::percent_decode("/tmp/100%"), "/tmp/100%");
        }
    }
}
