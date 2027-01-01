//! Finds a newer build on GitHub and installs it in place of the running app.
//!
//! Downloads go through the system's own `curl`, and archives are unpacked with `tar`
//! on Linux and `ditto` on macOS, so the app needs no TLS library of its own. Every
//! download is checked against the release's SHA-256 checksums before it is used.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::location::{save_window_size, update_dir};
use crate::{background, notice, window};

const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// Passed to the new build after an update, so it waits for this one to exit.
pub const AFTER_UPDATE: &str = "--after-update";

/// The newest release. There is only one at a time, and it has no version: its
/// `build.txt` holds the number of its build, which grows with every release.
#[derive(Debug, PartialEq)]
pub struct Release {
    build: u64,
    /// The SHA-256 of the download for this computer, if the release has one.
    checksum: Option<String>,
}

impl Release {
    /// Reads `build.txt`: the line `build 7`, then one with the checksum and the name of
    /// each file.
    fn parse(text: &str, file: &str) -> Option<Self> {
        let (mut build, mut checksum) = (None, None);
        for (first, rest) in text.lines().filter_map(|line| line.split_once(' ')) {
            let rest = rest.trim().trim_start_matches('*');
            match first {
                "build" => build = rest.parse().ok(),
                _ if first.len() == 64 && rest == file => {
                    checksum = Some(first.to_ascii_lowercase());
                }
                _ => {}
            }
        }
        Some(Self {
            build: build?,
            checksum,
        })
    }
}

/// The number of this build, which is never shown. Only builds made for a release have one.
fn this_build() -> Option<u64> {
    option_env!("PORTABLE_AUTHENTICATOR_BUILD_NUMBER")?
        .parse()
        .ok()
}

/// Development builds have no number to compare, so they never update.
pub fn enabled() -> bool {
    this_build().is_some()
}

/// Where the newest release has `file`.
fn address(file: &str) -> String {
    format!("{REPOSITORY}/releases/latest/download/{file}")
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
        // Otherwise curl reads brackets in an address as a list of addresses.
        .arg("--globoff")
        .args(["--user-agent", "portable-authenticator"])
        .args(args)
        .output()
        .map_err(|_| unavailable.to_owned())?;
    if !output.status.success() {
        return Err(failed.into());
    }
    Ok(output.stdout)
}

/// Asks GitHub for the newest release. `None` means this build is current.
pub fn check() -> Result<Option<Release>, String> {
    let file = asset_name().ok_or("There is no download for this computer.")?;
    let text = curl(&["--max-time", "20", "--", &address("build.txt")])?;
    let release = Release::parse(&String::from_utf8_lossy(&text), file)
        .ok_or("GitHub sent an unexpected answer. Try again later.")?;
    if Some(release.build) <= this_build() {
        return Ok(None);
    }
    if release.checksum.is_none() {
        return Err("There is a newer build, but it has no download for this computer.".into());
    }
    Ok(Some(release))
}

/// How to start the new build once it is in place.
pub enum Launch {
    Program(PathBuf),
    /// A macOS app bundle, started with `open`.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Bundle(PathBuf),
}

/// Downloads, checks and installs `release`, keeping the old build beside it until
/// the next start. `work` is an empty folder on the same drive as the app.
pub fn install(release: &Release, work: &Path) -> Result<Launch, String> {
    let name = asset_name().ok_or("There is no download for this computer.")?;
    let expected = release
        .checksum
        .as_deref()
        .ok_or("The release has no checksum for this download.")?;
    let _ = fs::remove_dir_all(work);
    fs::create_dir_all(work).map_err(|_| "Could not write next to the app.")?;
    let file = work.join(name);
    let file_text = file.to_string_lossy().into_owned();
    curl(&[
        "--max-time",
        "900",
        "--output",
        &file_text,
        "--",
        &address(name),
    ])?;
    let actual = sha256_hex(&file).map_err(|_| "Could not read the download.")?;
    if actual != expected {
        let _ = fs::remove_dir_all(work);
        // The release may have been replaced between the check and the download.
        return Err("The download is not complete. Try again.".into());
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

/// Starts the new build. The caller then quits, which frees the single-instance port.
pub fn restart(launch: Launch) -> Result<(), String> {
    let mut args: Vec<OsString> = std::env::args_os()
        .skip(1)
        .filter(|arg| arg != AFTER_UPDATE)
        .map(|arg| {
            // A vault's path. macOS starts the new build in another folder, where a
            // relative path would name another file.
            if arg.to_string_lossy().starts_with("--") {
                arg
            } else {
                crate::location::absolute(Path::new(&arg)).into_os_string()
            }
        })
        .collect();
    args.push(AFTER_UPDATE.into());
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
    let Some(old) = old_copy().filter(|old| old.exists()) else {
        return;
    };
    // Windows keeps the file of a program until it has ended, which the old build may
    // still be doing.
    std::thread::spawn(move || {
        for _ in 0..40 {
            let removed = if old.is_dir() {
                fs::remove_dir_all(&old)
            } else {
                fs::remove_file(&old)
            };
            if removed.is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    });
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

/// Moves `new` into the app's place, keeping the running build as `.old`.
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

/// Asks GitHub for a newer build. `quiet` reports only a newer build, for the check at
/// startup.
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
            Ok(Some(_)) => {
                ui.set_update_available(true);
                ui.set_update_status("There is a newer build.".into());
            }
            Ok(None) if !quiet => ui.set_update_status("This is the newest build.".into()),
            Err(message) if !quiet => ui.set_update_status(message.into()),
            _ => {}
        }
    });
}

/// Downloads and installs the newest build, then restarts into it.
pub(crate) fn install_update() {
    let ui = window();
    ui.set_updating(true);
    ui.set_update_status("Downloading the new build…".into());
    background(
        // Asks again which build is the newest: a release replaces the one before, whose
        // checksum would never match the new download.
        || match check()? {
            Some(release) => install(&release, &update_dir()),
            None => Err("This is the newest build.".into()),
        },
        |result| {
            let ui = window();
            let restarted = result.and_then(|launch| {
                save_window_size(&ui);
                restart(launch)
            });
            match restarted {
                // The new build waits for this one to exit before it takes over.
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
    open_page(&format!("{REPOSITORY}/releases/latest"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_release() {
        let sum = "AB".repeat(32);
        let text = format!("build 12\n{sum}  app.exe\n{sum} *other.zip\n");
        let release = Release::parse(&text, "app.exe").unwrap();
        assert_eq!(release.build, 12);
        assert_eq!(release.checksum, Some("ab".repeat(32)));
        let other = Release::parse(&text, "other.zip").unwrap();
        assert!(other.checksum.is_some());
        assert_eq!(Release::parse(&text, "app").unwrap().checksum, None);
        for bad in ["", "<html>Not found</html>", "build x\n"] {
            assert_eq!(Release::parse(bad, "app.exe"), None, "{bad}");
        }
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
}
