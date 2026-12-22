//! Where the app keeps its files. It is portable: the vault, settings, and everything
//! else live in one folder beside the app, never in a system data folder.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use slint::ComponentHandle;

use crate::{AppWindow, Theme, ThemeMode, notice};

/// The folder beside the app that holds all of its files.
const DATA_FOLDER: &str = "Portable Authenticator Data";
pub const VAULT_FILE: &str = "authenticator.vault";
/// Preferences that are not secret, kept with the vault so they travel with the app.
const SETTINGS_FILE: &str = "settings.json";
/// The smallest window the layout supports, matching the window's minimum size.
const MIN_WIDTH: u32 = 360;
const MIN_HEIGHT: u32 = 480;
const MAX_SIZE: u32 = 16_000;
/// Theme choices, in the order of the Appearance setting.
const THEMES: [&str; 3] = ["system", "light", "dark"];
/// Card sizes, in the order of the Card size setting.
const CARD_SIZES: [&str; 3] = ["small", "medium", "large"];
/// Minutes without input before a protected vault locks, in the order of the Lock after
/// inactivity setting. 0 never locks.
const LOCK_MINUTES: [u64; 4] = [0, 1, 5, 15];

fn executable_dir() -> Option<PathBuf> {
    let exe = plain(std::env::current_exe().ok()?.canonicalize().ok()?);
    exe.parent().map(Path::to_owned)
}

/// The folder the app runs from. On macOS that is the folder holding the `.app`
/// bundle, since files inside a bundle must not change.
fn app_dir() -> Option<PathBuf> {
    let dir = executable_dir()?;
    if cfg!(target_os = "macos")
        && let Some(bundle) = dir
            .ancestors()
            .find(|p| p.extension().is_some_and(|e| e == "app"))
    {
        return bundle.parent().map(Path::to_owned);
    }
    Some(dir)
}

/// The data folder beside the app. It is created when the first file is written.
pub(crate) fn data_dir() -> PathBuf {
    app_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(DATA_FOLDER)
}

fn default_vault_path() -> PathBuf {
    data_dir().join(VAULT_FILE)
}

pub fn absolute(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    path.canonicalize().map(plain).unwrap_or(path)
}

/// Removes the `\\?\` prefix Windows adds to canonical paths, where that is safe.
fn plain(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

fn settings_path() -> PathBuf {
    data_dir().join(SETTINGS_FILE)
}

/// Preferences that are not secret. Missing fields keep their defaults.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Settings {
    /// One of `THEMES`.
    pub theme: String,
    pub always_on_top: bool,
    /// Copy a code when it is shown.
    pub copy_automatically: bool,
    /// Look for a newer version when the app starts.
    pub check_for_updates: bool,
    pub start_minimized: bool,
    /// The window size when the app last closed, in logical pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_height: Option<u32>,
    pub maximized: bool,
    /// One of `CARD_SIZES`.
    pub card_size: String,
    /// One of `LOCK_MINUTES`.
    pub lock_after_minutes: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: THEMES[0].into(),
            always_on_top: false,
            copy_automatically: true,
            check_for_updates: true,
            start_minimized: false,
            window_width: None,
            window_height: None,
            maximized: false,
            card_size: CARD_SIZES[1].into(),
            lock_after_minutes: 0,
        }
    }
}

impl Settings {
    /// The saved settings. Without a settings file the app follows the system theme.
    pub fn load() -> Self {
        fs::read_to_string(settings_path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// The theme as an index into `THEMES`, the order of the Appearance setting.
    pub fn theme_choice(&self) -> i32 {
        THEMES.iter().position(|t| *t == self.theme).unwrap_or(0) as i32
    }

    pub fn set_theme_choice(&mut self, choice: i32) {
        self.theme = THEMES
            .get(choice as usize)
            .copied()
            .unwrap_or(THEMES[0])
            .into();
    }

    /// The card size as an index into `CARD_SIZES`. Unknown values mean medium.
    pub fn card_size_choice(&self) -> i32 {
        CARD_SIZES
            .iter()
            .position(|s| *s == self.card_size)
            .unwrap_or(1) as i32
    }

    pub fn set_card_size_choice(&mut self, choice: i32) {
        self.card_size = CARD_SIZES
            .get(choice as usize)
            .copied()
            .unwrap_or(CARD_SIZES[1])
            .into();
    }

    /// The Lock after inactivity choice as an index into `LOCK_MINUTES`. Unknown values
    /// mean off.
    pub fn auto_lock_choice(&self) -> i32 {
        LOCK_MINUTES
            .iter()
            .position(|m| *m == self.lock_after_minutes)
            .unwrap_or(0) as i32
    }

    pub fn set_auto_lock_choice(&mut self, choice: i32) {
        self.lock_after_minutes = LOCK_MINUTES.get(choice as usize).copied().unwrap_or(0);
    }

    /// Seconds without input before a protected vault locks; 0 never locks.
    pub fn lock_after_seconds(&self) -> u64 {
        LOCK_MINUTES[self.auto_lock_choice() as usize] * 60
    }

    /// Shows the settings in the window.
    pub fn apply(&self, ui: &AppWindow) {
        self.apply_theme(ui);
        if let (Some(width), Some(height)) = (self.window_width, self.window_height) {
            // Keep a damaged or edited file from making the window unusable.
            let width = width.clamp(MIN_WIDTH, MAX_SIZE) as f32;
            let height = height.clamp(MIN_HEIGHT, MAX_SIZE) as f32;
            ui.window().set_size(slint::LogicalSize::new(width, height));
        }
        if self.maximized || self.always_on_top {
            // Some window managers ignore the state of a window that is not shown yet, so
            // apply it once the event loop is running and the window is up.
            let (maximized, on_top) = (self.maximized, self.always_on_top);
            let ui = ui.as_weak();
            let _ = slint::invoke_from_event_loop(move || {
                slint::Timer::single_shot(std::time::Duration::from_millis(300), move || {
                    if let Some(ui) = ui.upgrade() {
                        if maximized {
                            ui.window().set_maximized(true);
                        }
                        if on_top {
                            ui.set_keep_on_top(true);
                        }
                    }
                });
            });
        }
    }

    fn apply_theme(&self, ui: &AppWindow) {
        let choice = self.theme_choice();
        let mode = match choice {
            1 => ThemeMode::Light,
            2 => ThemeMode::Dark,
            _ => ThemeMode::System,
        };
        ui.global::<Theme>().set_mode(mode);
        ui.set_theme_choice(choice);
        ui.set_auto_copy(self.copy_automatically);
        ui.set_check_updates(self.check_for_updates);
        ui.set_start_minimized(self.start_minimized);
        ui.set_card_size(self.card_size_choice());
        ui.set_auto_lock(self.auto_lock_choice());
    }
}

/// Changes and saves the settings, and returns whether they could be saved. The
/// settings file is only written once something differs from the saved values.
fn update_settings(change: impl FnOnce(&mut Settings)) -> bool {
    let mut settings = Settings::load();
    let before = settings.clone();
    change(&mut settings);
    if settings == before {
        return true;
    }
    let path = settings_path();
    let write = |text: String| {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        crate::files::write_atomic(&path, (text + "\n").as_bytes())
    };
    serde_json::to_string_pretty(&settings).is_ok_and(|text| write(text).is_ok())
}

/// Saves a setting changed in the window, and says so if it can't be kept.
pub fn change_setting(change: impl FnOnce(&mut Settings)) {
    if !update_settings(change) {
        notice("This setting is used until you close the app. Its folder is read-only.");
    }
}

/// Remembers the window's size for the next start. A maximized window keeps the size
/// it had before, so un-maximizing it later restores that size.
pub fn save_window_size(ui: &AppWindow) {
    let window = ui.window();
    if window.is_minimized() {
        return;
    }
    let maximized = window.is_maximized();
    let size = window.size().to_logical(window.scale_factor());
    update_settings(|settings| {
        settings.maximized = maximized;
        if !maximized && size.width >= 1.0 && size.height >= 1.0 {
            settings.window_width = Some(size.width.round() as u32);
            settings.window_height = Some(size.height.round() as u32);
        }
    });
}

/// The vault named on the command line, or the one in the data folder. Options such as
/// `--minimized` are skipped.
pub fn start_path() -> PathBuf {
    std::env::args_os()
        .skip(1)
        .find(|arg| !arg.to_string_lossy().starts_with("--"))
        .map(PathBuf::from)
        .unwrap_or_else(default_vault_path)
}

/// Where an update is downloaded and unpacked.
pub fn update_dir() -> PathBuf {
    data_dir().join("update")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplifies_windows_canonical_paths() {
        assert_eq!(
            plain(r"\\?\C:\Tools\a.vault".into()),
            PathBuf::from(r"C:\Tools\a.vault")
        );
        assert_eq!(
            plain(r"\\?\UNC\server\share\a.vault".into()),
            PathBuf::from(r"\\server\share\a.vault")
        );
        assert_eq!(
            plain("/home/me/a.vault".into()),
            PathBuf::from("/home/me/a.vault")
        );
    }

    #[test]
    fn reads_partial_and_unknown_settings() {
        let settings: Settings = serde_json::from_str(r#"{"theme":"light"}"#).unwrap();
        assert_eq!(settings.theme_choice(), 1);
        assert!(!settings.always_on_top);
        let settings: Settings =
            serde_json::from_str(r#"{"theme":"purple","always-on-top":true}"#).unwrap();
        assert_eq!(settings.theme_choice(), 0);
        assert!(settings.always_on_top);
        assert_eq!(settings.window_width, None);
        let settings: Settings =
            serde_json::from_str(r#"{"window-width":900,"window-height":640,"maximized":true}"#)
                .unwrap();
        assert_eq!(
            (settings.window_width, settings.window_height),
            (Some(900), Some(640))
        );
        assert!(settings.maximized);
        assert_eq!(settings.card_size_choice(), 1);
        let mut settings: Settings = serde_json::from_str(r#"{"card-size":"small"}"#).unwrap();
        assert_eq!(settings.card_size_choice(), 0);
        settings.set_card_size_choice(2);
        assert_eq!(settings.card_size, "large");
        settings.set_card_size_choice(7);
        assert_eq!(settings.card_size, "medium");
        assert_eq!(
            (settings.auto_lock_choice(), settings.lock_after_seconds()),
            (0, 0)
        );
        let mut settings: Settings = serde_json::from_str(r#"{"lock-after-minutes":5}"#).unwrap();
        assert_eq!(
            (settings.auto_lock_choice(), settings.lock_after_seconds()),
            (2, 300)
        );
        settings.set_auto_lock_choice(3);
        assert_eq!(settings.lock_after_minutes, 15);
        settings.set_auto_lock_choice(-1);
        assert_eq!(settings.lock_after_seconds(), 0);
        // A value the setting doesn't offer means off.
        let settings: Settings = serde_json::from_str(r#"{"lock-after-minutes":7}"#).unwrap();
        assert_eq!(settings.lock_after_seconds(), 0);
    }
}
