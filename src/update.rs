//! Finds a newer release on GitHub and installs it in place of the running app.
//!
//! Downloads go through the system's own `curl`, and archives are unpacked with `tar`
//! on Linux and `ditto` on macOS, so the app needs no TLS library of its own. Every
//! download is checked against the release's SHA-256 checksums before it is used.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

use crate::location::{save_window_size, update_dir};
use crate::{background, notice, window, with};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// Passed to the new version after an update, so it waits for this one to exit.
pub const AFTER_UPDATE: &str = "--after-update";

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    /// The release page, for its notes.
    pub page: String,
    asset_name: String,
    asset_url: String,
    sums_url: String,
}

/// Development builds have no version to compare, so they never update.
pub fn enabled() -> bool {
    VERSION != "0.0.0"
}

/// The release file built for this computer.
fn asset_name() -> Option<&'static str> {
    if cfg!(all(windows, target_arch = "x86_64")) {
        Some("portable-authenticator-windows-x64.exe")
    } else if cfg!(all(windows, target_arch = "aarch64")) {
        Some("portable-authenticator-windows-arm64.exe")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("portable-authenticator-linux-x64.tar.gz")
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        Some("portable-authenticator-linux-arm64.tar.gz")
    } else if cfg!(target_os = "macos") {
        Some("portable-authenticator-macos-universal.zip")
    } else {
        None
    }
}

/// Where a program that comes with Windows is. Windows looks for a bare name in the app's
/// own folder first, where a downloaded file of the same name could take its place.
#[cfg(windows)]
pub(crate) fn windows_program(relative: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    Path::new(&root).join(relative)
}

/// A command that shows no console window on Windows.
fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn curl(args: &[&str]) -> Result<Vec<u8>, String> {
    curl_with(
        args,
        "Could not check for updates: curl is not available.",
        "Could not reach GitHub. Check your internet connection.",
    )
}

/// Runs the system's `curl` over HTTPS only, and returns what it downloaded, or
/// `unavailable` when curl can't run and `failed` when the download fails. Put addresses
/// after `--`, so none can be read as an option.
pub(crate) fn curl_with(args: &[&str], unavailable: &str, failed: &str) -> Result<Vec<u8>, String> {
    #[cfg(windows)]
    let curl = windows_program(r"System32\curl.exe");
    #[cfg(not(windows))]
    let curl = "curl";
    // `-q` must come first: it makes curl ignore any `.curlrc` settings file.
    let output = command(curl)
        .args(["-q", "--proto", "=https", "--proto-redir", "=https"])
        .args(["--fail", "--silent", "--show-error", "--location"])
        .args(["--user-agent", "portable-authenticator"])
        .args(args)
        .output()
        .map_err(|_| unavailable.to_owned())?;
    if !output.status.success() {
        return Err(failed.into());
    }
    Ok(output.stdout)
}

/// Asks GitHub for the latest release. `None` means this version is current.
pub fn check() -> Result<Option<Release>, String> {
    const UNEXPECTED: &str = "GitHub sent an unexpected answer. Try again later.";
    let api = format!(
        "{}/releases/latest",
        REPOSITORY.replacen("https://github.com/", "https://api.github.com/repos/", 1)
    );
    let body = curl(&[
        "--max-time",
        "20",
        "--header",
        "Accept: application/vnd.github+json",
        "--",
        &api,
    ])?;
    let release: serde_json::Value = serde_json::from_slice(&body).map_err(|_| UNEXPECTED)?;
    let version = release["tag_name"]
        .as_str()
        .ok_or(UNEXPECTED)?
        .trim_start_matches('v')
        .to_owned();
    if !is_newer(&version, VERSION) {
        return Ok(None);
    }
    let asset_name = asset_name().ok_or("There is no download for this computer.")?;
    // Only addresses in this app's own repository are opened or downloaded.
    let checked = |url: Option<&str>, missing: &str| -> Result<String, String> {
        let url = url.ok_or(missing)?;
        if from_repository(url) {
            Ok(url.to_owned())
        } else {
            Err(UNEXPECTED.into())
        }
    };
    let url = |name: &str| {
        release["assets"]
            .as_array()?
            .iter()
            .find(|asset| asset["name"] == name)?["browser_download_url"]
            .as_str()
    };
    let page = match release["html_url"].as_str() {
        Some(page) => checked(Some(page), UNEXPECTED)?,
        None => REPOSITORY.to_owned(),
    };
    Ok(Some(Release {
        page,
        asset_url: checked(
            url(asset_name),
            "This release has no download for this computer.",
        )?,
        sums_url: checked(url("SHA256SUMS.txt"), UNEXPECTED)?,
        asset_name: asset_name.to_owned(),
        version,
    }))
}

/// Whether `url` is a page or file in this app's repository on GitHub.
fn from_repository(url: &str) -> bool {
    let prefix = format!("{REPOSITORY}/");
    // GitHub ignores the case of owner and repository names.
    let same_repository = url
        .get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(&prefix));
    same_repository
        && !url.contains("..")
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Compares `1.2.3` style versions. Missing numbers count as zero, so a release tagged
/// `v0.1` matches a build of version `0.1.0`. A pre-release such as `1.2.3-beta.1` comes
/// before `1.2.3` itself.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    fn parse(version: &str) -> Option<(u64, u64, u64, bool)> {
        let (numbers, pre) = match version.split_once('-') {
            Some((numbers, _)) => (numbers, true),
            None => (version, false),
        };
        let mut parts = numbers.split('.').map(|p| p.parse::<u64>().ok());
        let mut next = |required: bool| match parts.next() {
            Some(part) => part,
            None if required => None,
            None => Some(0),
        };
        let version = (next(true)?, next(false)?, next(false)?, !pre);
        parts.next().is_none().then_some(version)
    }
    matches!((parse(candidate), parse(current)), (Some(c), Some(v)) if c > v)
}

/// How to start the new version once it is in place.
pub enum Launch {
    Program(PathBuf),
    /// A macOS app bundle, started with `open`.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Bundle(PathBuf),
}

/// Downloads, checks and installs `release`, keeping the old version beside it until
/// the next start. `work` is an empty folder on the same drive as the app.
pub fn install(release: &Release, work: &Path) -> Result<Launch, String> {
    let _ = fs::remove_dir_all(work);
    fs::create_dir_all(work).map_err(|_| "Could not write next to the app.")?;
    let file = work.join(&release.asset_name);
    let file_text = file.to_string_lossy().into_owned();
    curl(&[
        "--max-time",
        "900",
        "--output",
        &file_text,
        "--",
        &release.asset_url,
    ])?;

    let sums = curl(&["--max-time", "60", "--", &release.sums_url])?;
    let expected = String::from_utf8_lossy(&sums)
        .lines()
        .find_map(|line| {
            let (hash, name) = line.split_once(char::is_whitespace)?;
            (name.trim().trim_start_matches('*') == release.asset_name).then(|| hash.to_lowercase())
        })
        .ok_or("The release has no checksum for this download.")?;
    let actual = sha256_hex(&file).map_err(|_| "Could not read the download.")?;
    if actual != expected {
        let _ = fs::remove_dir_all(work);
        return Err("The download did not match its checksum, so it was not installed.".into());
    }
    platform::install(&file, work)
}

/// The SHA-256 of a file in hexadecimal, read in pieces so a large download is never
/// held in memory whole.
fn sha256_hex(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => hasher.update(&buffer[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    let hash = hasher.finalize();
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

/// Starts the new version. The caller then quits, which frees the single-instance port.
pub fn restart(launch: Launch) -> Result<(), String> {
    let mut args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|arg| arg != AFTER_UPDATE)
        .collect();
    args.push(AFTER_UPDATE.to_owned());
    let started = match launch {
        Launch::Program(path) => Command::new(path).args(&args).spawn(),
        Launch::Bundle(path) => Command::new("/usr/bin/open")
            .arg("-n")
            .arg(path)
            .arg("--args")
            .args(&args)
            .spawn(),
    };
    started
        .map(drop)
        .map_err(|_| "The update was installed. Start the app again to use it.".into())
}

/// Removes what an earlier update left behind.
pub fn clean_up(work: &Path) {
    let _ = fs::remove_dir_all(work);
    if let Some(old) = old_copy() {
        if old.is_dir() {
            let _ = fs::remove_dir_all(old);
        } else {
            let _ = fs::remove_file(old);
        }
    }
}

/// Opens a web page in the default browser.
pub fn open_page(url: &str) {
    #[cfg(windows)]
    let program = windows_program("explorer.exe");
    #[cfg(target_os = "macos")]
    let program = "/usr/bin/open";
    #[cfg(not(any(windows, target_os = "macos")))]
    let program = "xdg-open";
    let _ = command(program).arg(url).spawn();
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The app bundle on macOS, or the executable elsewhere.
fn installed() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if cfg!(target_os = "macos") {
        exe.ancestors()
            .find(|p| p.extension().is_some_and(|e| e == "app"))
            .map(Path::to_owned)
    } else {
        Some(exe)
    }
}

fn old_copy() -> Option<PathBuf> {
    installed().map(|path| with_suffix(&path, ".old"))
}

/// Moves `new` into the app's place, keeping the running version as `.old`.
fn swap(new: &Path) -> Result<PathBuf, String> {
    let current = installed().ok_or("Could not find the app to update.")?;
    let old = with_suffix(&current, ".old");
    let _ = fs::remove_file(&old);
    let _ = fs::remove_dir_all(&old);
    fs::rename(&current, &old).map_err(|_| "Could not replace the app. Is its folder writable?")?;
    if fs::rename(new, &current).is_err() {
        let _ = fs::rename(&old, &current);
        return Err("Could not replace the app. Is its folder writable?".into());
    }
    Ok(current)
}

#[cfg(windows)]
mod platform {
    use std::path::Path;

    use super::{Launch, swap};

    pub fn install(file: &Path, _work: &Path) -> Result<Launch, String> {
        // A running program can be renamed on Windows, but not overwritten.
        swap(file).map(Launch::Program)
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::path::Path;

    use super::{Launch, command, swap};

    pub fn install(file: &Path, work: &Path) -> Result<Launch, String> {
        let unpacked = command("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(file)
            .arg(work)
            .status()
            .is_ok_and(|status| status.success());
        let app = work.join("Portable Authenticator.app");
        if !unpacked || !app.is_dir() {
            return Err("Could not unpack the update.".into());
        }
        swap(&app).map(Launch::Bundle)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    use super::{Launch, command, swap};

    pub fn install(file: &Path, work: &Path) -> Result<Launch, String> {
        let unpacked = command("tar")
            .arg("-xzf")
            .arg(file)
            .arg("-C")
            .arg(work)
            .status()
            .is_ok_and(|status| status.success());
        let program = work.join("portable-authenticator");
        if !unpacked || !program.is_file() {
            return Err("Could not unpack the update.".into());
        }
        let _ = std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755));
        swap(&program).map(Launch::Program)
    }
}

// In the window --------------------------------------------------------------------
//
// The update banner and the updates row in Vault settings.

/// Asks GitHub for a newer version. `quiet` reports only a newer version, for the check
/// at startup.
pub(crate) fn check_for_update(quiet: bool) {
    let ui = window();
    if !enabled() {
        ui.set_update_status("Development builds don't check for updates.".into());
        return;
    }
    if !quiet {
        ui.set_update_status("Checking for updates…".into());
    }
    background(check, move |result| {
        let ui = window();
        match result {
            Ok(Some(release)) => {
                ui.set_update_version(release.version.as_str().into());
                ui.set_update_status(format!("Version {} is available.", release.version).into());
                with(|app| app.release = Some(release));
            }
            Ok(None) if !quiet => ui.set_update_status("You have the latest version.".into()),
            Err(message) if !quiet => ui.set_update_status(message.into()),
            _ => {}
        }
    });
}

/// Downloads and installs the newer version, then restarts into it.
pub(crate) fn install_update() {
    let Some(release) = with(|app| app.release.clone()) else {
        return;
    };
    let ui = window();
    ui.set_updating(true);
    ui.set_update_status(format!("Downloading version {}…", release.version).into());
    background(
        move || install(&release, &update_dir()),
        |result| {
            let ui = window();
            let restarted = result.and_then(|launch| {
                save_window_size(&ui);
                restart(launch)
            });
            match restarted {
                // The new version waits for this one to exit before it takes over.
                Ok(()) => {
                    let _ = slint::quit_event_loop();
                }
                Err(message) => {
                    ui.set_updating(false);
                    ui.set_update_status(message.as_str().into());
                    notice(&message);
                }
            }
        },
    );
}

pub(crate) fn open_release_page() {
    if let Some(release) = with(|app| app.release.clone()) {
        open_page(&release.page);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_trusts_addresses_in_this_repository() {
        let release = format!("{REPOSITORY}/releases/download/v1.2.0/SHA256SUMS.txt");
        assert!(from_repository(&release));
        assert!(from_repository(&format!(
            "{REPOSITORY}/releases/tag/v1.2.0"
        )));
        assert!(from_repository(
            &release.to_uppercase().replacen("HTTPS", "https", 1)
        ));
        assert!(
            !from_repository(REPOSITORY),
            "the repository itself has no file"
        );
        assert!(!from_repository(&format!(
            "{REPOSITORY}-fork/releases/tag/v1"
        )));
        assert!(!from_repository(&format!("{REPOSITORY}/../../other/repo")));
        assert!(!from_repository(&format!("{REPOSITORY}/releases/x y")));
        assert!(!from_repository(
            "https://github.com/someone/else/releases/tag/v1"
        ));
        assert!(!from_repository("http://github.com/a/b/releases/tag/v1"));
        assert!(!from_repository("--output=/tmp/x"));
        assert!(!from_repository(""));
    }

    #[test]
    fn hashes_files_in_pieces() {
        let path = std::env::temp_dir().join(crate::otp::new_account_id());
        fs::write(&path, "abc").unwrap();
        assert_eq!(
            sha256_hex(&path).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let big = vec![7u8; 200 * 1024];
        fs::write(&path, big.as_slice()).unwrap();
        let expected: String = Sha256::digest(big.as_slice())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(sha256_hex(&path).unwrap(), expected);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("1.0.1", "1.0.0"));
        assert!(is_newer("1.10.0", "1.9.9"));
        assert!(is_newer("2.0.0", "1.99.99"));
        assert!(is_newer("1.1.0", "1.1.0-beta.2"));
        assert!(!is_newer("1.1.0-beta.2", "1.1.0"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("0.9.0", "1.0.0"));
        assert!(is_newer("1.0", "0.9.0"));
        assert!(is_newer("0.2", "0.1.0"));
        assert!(is_newer("1", "0.9.9"));
        assert!(!is_newer("0.1", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1"));
        assert!(!is_newer("1.2.3.4", "1.0.0"));
        assert!(!is_newer("1..2", "1.0.0"));
        assert!(!is_newer("garbage", "1.0.0"));
    }
}
