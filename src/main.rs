#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod imports;
mod otp;
mod vault;

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

use otp::{Account, Algorithm, Kind, MAX_COUNTER, RecoveryCode, Spec};
use vault::{Key, Vault, VaultError};

slint::include_modules!();

const VAULT_FILE: &str = "authenticator.vault";
const OPEN_FAILED: &str =
    "Could not open the vault. Check the folder and close any other instance using it.";
const READ_ONLY: &str = "This folder is read-only. Move Portable Authenticator to a folder \
     you can write to, such as a USB drive or your Documents, or choose a vault folder.";

/// An action waiting for the person to confirm it.
enum Pending {
    CreateWithoutPassword,
    ExportLinks,
    Remove(String),
}

struct App {
    ui: slint::Weak<AppWindow>,
    vault: Option<Vault>,
    /// Every account, in display order. Empty while the vault is locked.
    accounts: Vec<Account>,
    rows: Rc<VecModel<AccountRow>>,
    /// The account shown in each row, with the time step its code was made for.
    shown: Vec<(String, u64)>,
    now: u64,
    clipboard: Option<arboard::Clipboard>,
    copied: Option<String>,
    clipboard_timer: Timer,
    notice_timer: Timer,
    pending: Option<Pending>,
    editing: Option<String>,
    backup: Option<String>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` with the app state. Never call it while a native dialog is open, since
/// dialogs run a nested event loop that can call back into the app.
fn with<R>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|app| f(app.borrow_mut().as_mut().expect("the app is running")))
}

fn window() -> AppWindow {
    with(|app| app.ui.upgrade()).expect("the window is open")
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Runs `work` on a worker thread, then `done` with its result on the UI thread.
fn background<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T) + Send + 'static,
) {
    std::thread::spawn(move || {
        let result = work();
        let _ = slint::invoke_from_event_loop(move || done(result));
    });
}

fn notice(message: &str) {
    let ui = window();
    ui.set_notice(message.into());
    ui.set_notice_shown(true);
    let weak = ui.as_weak();
    with(|app| {
        app.notice_timer
            .start(TimerMode::SingleShot, Duration::from_secs(4), move || {
                if let Some(ui) = weak.upgrade() {
                    ui.set_notice_shown(false);
                }
            });
    });
}

fn close_dialog() {
    with(|app| {
        app.pending = None;
        app.editing = None;
        app.backup = None;
    });
    let ui = window();
    ui.set_dialog(DialogKind::None);
    ui.set_dialog_busy(false);
    ui.set_dialog_error(SharedString::new());
}

fn confirm(title: &str, detail: &str, action: &str, pending: Pending) {
    with(|app| app.pending = Some(pending));
    let ui = window();
    ui.set_confirm_title(title.into());
    ui.set_confirm_detail(detail.into());
    ui.set_confirm_action(action.into());
    ui.set_dialog_error(SharedString::new());
    ui.set_dialog(DialogKind::Confirm);
}

// Vault location ---------------------------------------------------------------------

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

/// The app is portable: its vault lives beside it, never in a system data folder.
fn default_vault_path() -> PathBuf {
    app_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(VAULT_FILE)
}

fn absolute(path: &Path) -> PathBuf {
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

/// Opens the vault at `path` and shows its lock screen, or opens it directly when it
/// has no password.
fn open_vault(path: &Path) {
    let path = absolute(path);
    let current = with(|app| app.vault.as_ref().map(|v| v.path().to_owned()));
    if current
        .as_deref()
        .is_some_and(|c| vault::is_vault_file(c, &path))
    {
        return;
    }
    // Release the current vault first, in case the new path is the same file.
    let previous = with(|app| app.vault.take());
    match Vault::open(&path) {
        Ok(vault) => {
            drop(previous);
            let exists = vault.exists();
            with(|app| {
                app.vault = Some(vault);
                app.accounts.clear();
            });
            let ui = window();
            ui.set_vault_exists(exists);
            ui.set_startup_error(SharedString::new());
            ui.set_entry_error(SharedString::new());
            ui.set_screen(Screen::Entry);
            open_without_password();
        }
        Err(error) => {
            let message = match error.kind() {
                std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem => {
                    READ_ONLY
                }
                _ => OPEN_FAILED,
            };
            let restored = previous.is_some();
            with(|app| app.vault = previous);
            if restored {
                notice(message);
            } else {
                window().set_startup_error(message.into());
                window().set_screen(Screen::Entry);
            }
        }
    }
}

fn open_without_password() {
    let Some(data) = with(|app| app.vault.as_ref().filter(|v| v.exists()).map(Vault::read)) else {
        return;
    };
    let data = match data {
        Ok(data) => data,
        Err(_) => {
            window().set_startup_error(VaultError::Io.message(false).into());
            return;
        }
    };
    if !vault::opens_without_password(&data) {
        return;
    }
    match vault::decrypt(&data, "") {
        Ok((accounts, key)) => {
            with(|app| app.vault.as_mut().map(|v| v.unlocked(key)));
            enter(accounts);
        }
        Err(error) => window().set_startup_error(error.message(false).into()),
    }
}

/// Shows the accounts of a vault that was just unlocked.
fn enter(accounts: Vec<Account>) {
    let protected = with(|app| {
        app.accounts = accounts;
        app.vault.as_ref().is_none_or(Vault::is_protected)
    });
    let ui = window();
    ui.set_entry_error(SharedString::new());
    ui.set_protected(protected);
    ui.set_page(Page::Accounts);
    ui.set_query(SharedString::new());
    ui.set_vault_path(
        with(|app| app.vault.as_ref().map(|v| v.path().display().to_string()))
            .unwrap_or_default()
            .into(),
    );
    ui.set_screen(Screen::Workspace);
    refresh();
}

// Account list -----------------------------------------------------------------------

fn tone(account: &Account) -> i32 {
    let sum: u32 = account
        .title()
        .to_lowercase()
        .encode_utf16()
        .map(u32::from)
        .sum();
    (sum % 4) as i32
}

fn format_code(code: &str) -> SharedString {
    let split = code.len().div_ceil(2);
    format!("{} {}", &code[..split], &code[split..]).into()
}

fn remaining(account: &Account, now: u64) -> i32 {
    match account.kind {
        Kind::Totp => (account.period - now % account.period).min(i32::MAX as u64) as i32,
        Kind::Hotp => 0,
    }
}

fn step(account: &Account, now: u64) -> u64 {
    match account.kind {
        Kind::Totp => now / account.period,
        Kind::Hotp => account.counter,
    }
}

fn row(account: &Account, index: usize, total: usize, now: u64) -> AccountRow {
    let title = account.title();
    AccountRow {
        id: account.id.as_str().into(),
        title: title.into(),
        subtitle: if account.issuer.is_empty() {
            account.kind.as_str().to_uppercase().into()
        } else {
            account.name.as_str().into()
        },
        initial: title
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_default()
            .into(),
        code: if account.kind == Kind::Totp {
            format_code(&account.code(now))
        } else {
            SharedString::new()
        },
        timed: account.kind == Kind::Totp,
        period: account.period.min(i32::MAX as u64) as i32,
        remaining: remaining(account, now),
        counter: account.counter.to_string().into(),
        favorite: account.favorite,
        tone: tone(account),
        recovery_count: account.recovery.iter().filter(|c| !c.used).count() as i32,
        can_up: index > 0,
        can_down: index + 1 < total,
    }
}

/// Rebuilds the visible rows after the accounts, page or search change.
fn refresh() {
    let ui = window();
    let favorites = ui.get_page() == Page::Favorites;
    let query = ui.get_query().trim().to_lowercase();
    with(|app| {
        let now = unix_now();
        app.now = now;
        let total = app.accounts.len();
        let mut rows = Vec::new();
        app.shown.clear();
        for (index, account) in app.accounts.iter().enumerate() {
            let text = format!("{} {}", account.name, account.issuer).to_lowercase();
            if (favorites && !account.favorite) || !text.contains(&query) {
                continue;
            }
            rows.push(row(account, index, total, now));
            app.shown.push((account.id.clone(), step(account, now)));
        }
        app.rows.set_vec(rows);
    });
    ui.set_account_count(with(|app| app.accounts.len()) as i32);
}

/// Updates the countdowns each second, and the codes whose time step changed.
fn tick() {
    let now = unix_now();
    with(|app| {
        if app.now == now {
            return;
        }
        app.now = now;
        for (index, (id, last)) in app.shown.iter_mut().enumerate() {
            let Some(account) = app.accounts.iter().find(|a| &a.id == id) else {
                continue;
            };
            if account.kind != Kind::Totp {
                continue;
            }
            let Some(mut data) = app.rows.row_data(index) else {
                continue;
            };
            data.remaining = remaining(account, now);
            if step(account, now) != *last {
                *last = step(account, now);
                data.code = format_code(&account.code(now));
            }
            app.rows.set_row_data(index, data);
        }
    });
}

/// Saves `accounts` and shows them. Returns false when the vault could not be written.
fn save(accounts: Vec<Account>) -> bool {
    let saved = with(|app| match app.vault.as_ref().map(|v| v.save(&accounts)) {
        Some(Ok(())) => {
            app.accounts = accounts;
            true
        }
        _ => false,
    });
    if saved {
        refresh();
    } else {
        notice("Could not save your changes.");
    }
    saved
}

/// Adds the accounts that aren't in the vault yet. Matching ignores the HOTP counter,
/// so importing again can't rewind it.
fn merge(incoming: Vec<Account>) {
    let mut merged = with(|app| app.accounts.clone());
    let additions = incoming
        .into_iter()
        .filter(|account| {
            let identity = account.identity();
            if merged.iter().any(|a| a.identity() == identity) {
                return false;
            }
            merged.push(account.clone());
            true
        })
        .count();
    if additions == 0 {
        notice("These accounts are already in your vault.");
    } else if save(merged) {
        notice(&if additions == 1 {
            "Account added".to_owned()
        } else {
            format!("{additions} accounts added")
        });
    }
}

// Clipboard ----------------------------------------------------------------------------

fn copy_code(id: &str) {
    let now = unix_now();
    let Some(account) = with(|app| app.accounts.iter().find(|a| a.id == id).cloned()) else {
        return;
    };
    let code = account.code(now);
    if account.kind == Kind::Hotp {
        if account.counter == MAX_COUNTER {
            notice("This account has reached its counter limit.");
            return;
        }
        // Commit the next counter before the code can be used.
        let accounts = with(|app| {
            app.accounts
                .iter()
                .map(|a| {
                    let mut a = a.clone();
                    if a.id == id {
                        a.counter += 1;
                    }
                    a
                })
                .collect()
        });
        if !save(accounts) {
            return;
        }
    }
    notice(if copy_to_clipboard(code) {
        "Code copied"
    } else {
        "Could not copy the code."
    });
}

/// Copies a secret to the clipboard and clears it again after 30 seconds.
fn copy_to_clipboard(text: String) -> bool {
    with(|app| {
        if app.clipboard.is_none() {
            app.clipboard = arboard::Clipboard::new().ok();
        }
        let ok = app
            .clipboard
            .as_mut()
            .is_some_and(|c| c.set_text(text.clone()).is_ok());
        if ok {
            app.copied = Some(text);
            app.clipboard_timer.start(
                TimerMode::SingleShot,
                Duration::from_secs(30),
                clear_clipboard,
            );
        }
        ok
    })
}

/// Clears a copied code from the clipboard, unless something else was copied since.
fn clear_clipboard() {
    with(|app| {
        app.clipboard_timer.stop();
        let (Some(code), Some(clipboard)) = (app.copied.take(), app.clipboard.as_mut()) else {
            return;
        };
        if clipboard.get_text().is_ok_and(|text| text == code) {
            let _ = clipboard.clear();
        }
    });
}

// Files --------------------------------------------------------------------------------

fn file_dialog(title: &str) -> rfd::FileDialog {
    let dialog = rfd::FileDialog::new().set_title(title);
    match with(|app| app.ui.upgrade()) {
        Some(ui) => dialog.set_parent(&ui.window().window_handle()),
        None => dialog,
    }
}

/// Reads a file of at most `limit` bytes. Errors are messages to show.
fn read_limited(path: &Path, limit: u64, too_large: &str, failed: &str) -> Result<Vec<u8>, String> {
    match fs::metadata(path) {
        Ok(meta) if meta.len() > limit => Err(too_large.to_owned()),
        Ok(_) => fs::read(path).map_err(|_| failed.to_owned()),
        Err(_) => Err(failed.to_owned()),
    }
}

fn import_links() {
    let Some(path) = file_dialog("Import setup links")
        .add_filter("Setup links", &["txt"])
        .add_filter("All files", &["*"])
        .pick_file()
    else {
        return;
    };
    const FAILED: &str = "Could not import that file.";
    let result = read_limited(
        &path,
        2 * 1024 * 1024,
        "Choose a text file under 2 MB.",
        FAILED,
    )
    .and_then(|bytes| String::from_utf8(bytes).map_err(|_| FAILED.to_owned()))
    .and_then(|text| imports::read_setup_links(&text).map_err(|e| e.0));
    match result {
        Ok(accounts) => merge(accounts),
        Err(message) => notice(&message),
    }
}

/// Gives backup accounts new ids, so they never collide with existing ones.
fn from_backup(accounts: Vec<Account>) -> Vec<Account> {
    accounts
        .into_iter()
        .map(|mut a| {
            a.id = otp::new_account_id();
            a
        })
        .collect()
}

fn import_backup() {
    let Some(path) = file_dialog("Import encrypted backup")
        .add_filter("Vault backups", &["vault"])
        .add_filter("All files", &["*"])
        .pick_file()
    else {
        return;
    };
    let data = match read_limited(
        &path,
        8 * 1024 * 1024,
        "Choose a vault backup under 8 MB.",
        "Could not import that backup.",
    ) {
        Ok(bytes) => String::from_utf8(bytes).unwrap_or_default(),
        Err(message) => return notice(&message),
    };
    if vault::opens_without_password(&data) {
        match vault::decrypt(&data, "") {
            Ok((accounts, _)) => merge(from_backup(accounts)),
            Err(error) => notice(error.message(true)),
        }
        return;
    }
    with(|app| app.backup = Some(data));
    let ui = window();
    ui.set_password_mode(PasswordMode::Backup);
    ui.set_dialog_error(SharedString::new());
    ui.set_dialog(DialogKind::Password);
}

fn save_location(title: &str, name: &str) -> Option<PathBuf> {
    file_dialog(title).set_file_name(name).save_file()
}

fn save_backup() {
    let Some(vault_path) = with(|app| app.vault.as_ref().map(|v| v.path().to_owned())) else {
        return;
    };
    let Some(path) = save_location("Save encrypted backup", "authenticator-backup.vault") else {
        return;
    };
    if vault::is_vault_file(&vault_path, &path) {
        return notice("Choose a different file for the export.");
    }
    match fs::copy(&vault_path, &path) {
        Ok(_) => notice("Encrypted backup saved"),
        Err(_) => notice("Could not save the export."),
    }
}

fn export_links() {
    let Some(vault_path) = with(|app| app.vault.as_ref().map(|v| v.path().to_owned())) else {
        return;
    };
    let Some(path) = save_location("Export setup links", "authenticator-accounts.txt") else {
        return;
    };
    if vault::is_vault_file(&vault_path, &path) {
        return notice("Choose a different file for the export.");
    }
    let text: String = with(|app| app.accounts.iter().map(|a| a.to_uri() + "\n").collect());
    match fs::write(&path, text) {
        Ok(()) => notice("Setup links exported"),
        Err(_) => notice("Could not save the export."),
    }
}

// Dialogs ------------------------------------------------------------------------------

fn open_account_dialog(editing: Option<&Account>) {
    with(|app| app.editing = editing.map(|a| a.id.clone()));
    let ui = window();
    ui.set_account_editing(editing.is_some());
    ui.set_account_key(SharedString::new());
    ui.set_account_name(editing.map(|a| a.name.as_str()).unwrap_or_default().into());
    ui.set_account_issuer(
        editing
            .map(|a| a.issuer.as_str())
            .unwrap_or_default()
            .into(),
    );
    ui.set_account_advanced(false);
    ui.set_account_kind(0);
    ui.set_account_algorithm(0);
    ui.set_account_digits(0);
    ui.set_account_period("30".into());
    ui.set_account_counter("0".into());
    ui.set_dialog_error(SharedString::new());
    ui.set_dialog_busy(false);
    ui.set_dialog(DialogKind::Account);
}

fn save_account() {
    let ui = window();
    if ui.get_dialog_busy() {
        return;
    }
    let editing = with(|app| app.editing.clone());
    let result = if let Some(id) = editing {
        let name = ui.get_account_name().trim().to_owned();
        let issuer = ui.get_account_issuer().trim().to_owned();
        if name.is_empty() {
            Err("Enter an account name.".into())
        } else {
            let accounts = with(|app| {
                app.accounts
                    .iter()
                    .map(|a| {
                        let mut a = a.clone();
                        if a.id == id {
                            a.name.clone_from(&name);
                            a.issuer.clone_from(&issuer);
                        }
                        a
                    })
                    .collect()
            });
            close_dialog();
            save(accounts);
            return;
        }
    } else {
        let key = ui.get_account_key().to_string();
        if key.trim().to_lowercase().starts_with("otpauth") {
            imports::read_setup_links(&key)
        } else {
            let kind = if ui.get_account_kind() == 1 {
                Kind::Hotp
            } else {
                Kind::Totp
            };
            Account::new(Spec {
                name: ui.get_account_name().into(),
                issuer: ui.get_account_issuer().into(),
                secret: key,
                kind,
                algorithm: Algorithm::ALL[ui.get_account_algorithm().clamp(0, 2) as usize],
                digits: 6 + ui.get_account_digits().clamp(0, 3) as u32,
                period: match kind {
                    Kind::Totp => ui.get_account_period().trim().parse().unwrap_or(0),
                    Kind::Hotp => 30,
                },
                counter: match kind {
                    Kind::Hotp => ui.get_account_counter().trim().parse().unwrap_or(u64::MAX),
                    Kind::Totp => 0,
                },
            })
            .map(|a| vec![a])
        }
    };
    match result {
        Ok(accounts) => {
            close_dialog();
            merge(accounts);
        }
        Err(error) => ui.set_dialog_error(error.0.into()),
    }
}

fn read_qr_image() {
    let Some(path) = file_dialog("Import QR image")
        .add_filter("QR images", &["png", "jpg", "jpeg", "webp", "bmp"])
        .pick_file()
    else {
        return;
    };
    let ui = window();
    ui.set_dialog_busy(true);
    ui.set_dialog_error(SharedString::new());
    background(
        move || {
            let bytes = read_limited(
                &path,
                16 * 1024 * 1024,
                "Choose an image under 16 MB.",
                "Could not open that image.",
            )?;
            let link = imports::read_qr_image(&bytes).map_err(|e| e.0)?;
            imports::read_setup_links(&link).map_err(|e| e.0)
        },
        |result| {
            let ui = window();
            ui.set_dialog_busy(false);
            match result {
                Ok(accounts) => {
                    close_dialog();
                    merge(accounts);
                }
                Err(message) => ui.set_dialog_error(message.into()),
            }
        },
    );
}

// Recovery codes -------------------------------------------------------------------------

fn open_recovery(account: &Account) {
    with(|app| app.editing = Some(account.id.clone()));
    let ui = window();
    let label = if account.issuer.is_empty() {
        account.name.clone()
    } else {
        format!("{} · {}", account.issuer, account.name)
    };
    ui.set_recovery_account(label.into());
    ui.set_recovery_input(SharedString::new());
    ui.set_recovery_status(SharedString::new());
    ui.set_dialog_error(SharedString::new());
    show_recovery_codes();
    ui.set_dialog(DialogKind::Recovery);
}

/// The account whose recovery codes are open.
fn recovery_account() -> Option<Account> {
    with(|app| {
        let id = app.editing.as_ref()?;
        app.accounts.iter().find(|a| &a.id == id).cloned()
    })
}

fn show_recovery_codes() {
    let rows: Vec<RecoveryRow> = recovery_account()
        .map(|account| {
            account
                .recovery
                .iter()
                .map(|c| RecoveryRow {
                    code: c.code.as_str().into(),
                    used: c.used,
                })
                .collect()
        })
        .unwrap_or_default();
    window().set_recovery_codes(ModelRc::new(VecModel::from(rows)));
}

/// Changes the open account's recovery codes and saves the vault.
fn update_recovery(change: impl FnOnce(&mut Vec<RecoveryCode>)) -> bool {
    let Some(id) = with(|app| app.editing.clone()) else {
        return false;
    };
    let mut accounts = with(|app| app.accounts.clone());
    let Some(account) = accounts.iter_mut().find(|a| a.id == id) else {
        return false;
    };
    change(&mut account.recovery);
    let saved = save(accounts);
    show_recovery_codes();
    saved
}

fn add_recovery_codes(text: &str) {
    let ui = window();
    let codes = otp::read_recovery_codes(text);
    if codes.is_empty() {
        ui.set_dialog_error("No recovery codes were found in that text.".into());
        return;
    }
    let mut added = 0;
    let saved = update_recovery(|recovery| {
        for code in codes {
            if !recovery.iter().any(|c| c.code == code) {
                recovery.push(RecoveryCode { code, used: false });
                added += 1;
            }
        }
    });
    if !saved {
        ui.set_dialog_error("Could not save your changes.".into());
        return;
    }
    ui.set_dialog_error(SharedString::new());
    ui.set_recovery_input(SharedString::new());
    ui.set_recovery_status(
        match added {
            0 => "These codes are already saved.".to_owned(),
            1 => "1 recovery code added.".to_owned(),
            n => format!("{n} recovery codes added."),
        }
        .into(),
    );
}

fn import_recovery_codes() {
    let Some(path) = file_dialog("Import recovery codes")
        .add_filter("Text files", &["txt"])
        .add_filter("All files", &["*"])
        .pick_file()
    else {
        return;
    };
    const FAILED: &str = "Could not read that file.";
    match read_limited(&path, 1024 * 1024, "Choose a text file under 1 MB.", FAILED)
        .and_then(|bytes| String::from_utf8(bytes).map_err(|_| FAILED.to_owned()))
    {
        Ok(text) => add_recovery_codes(&text),
        Err(message) => window().set_dialog_error(message.into()),
    }
}

fn save_recovery_codes() {
    let Some(account) = recovery_account() else {
        return;
    };
    let name: String = account
        .title()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let Some(path) = save_location("Save recovery codes", &format!("{name}-recovery-codes.txt"))
    else {
        return;
    };
    let mut text = format!(
        "# Recovery codes for {} ({})\n# Each code works once. Keep this file somewhere safe.\n\n",
        account.title(),
        account.name
    );
    for code in &account.recovery {
        text.push_str(&code.code);
        text.push_str(if code.used { "  (used)\n" } else { "\n" });
    }
    let ui = window();
    match fs::write(&path, text) {
        Ok(()) => ui.set_recovery_status("Recovery codes saved to a text file.".into()),
        Err(_) => ui.set_dialog_error("Could not save the file.".into()),
    }
}

fn copy_recovery_code(index: usize) {
    let Some(code) = recovery_account().and_then(|a| a.recovery.get(index).cloned()) else {
        return;
    };
    let ui = window();
    if copy_to_clipboard(code.code) {
        ui.set_recovery_status(
            "Code copied. It is cleared from the clipboard after 30 seconds.".into(),
        );
    } else {
        ui.set_dialog_error("Could not copy the code.".into());
    }
}

fn validate_new(password: &str, confirm: &str) -> Result<(), &'static str> {
    if password.is_empty() {
        Err("Enter your password.")
    } else if password.chars().count() < 8 {
        Err("Use at least eight characters.")
    } else if password != confirm {
        Err("The passwords do not match.")
    } else {
        Ok(())
    }
}

fn submit_dialog_password(current: String, new: String, confirm: String) {
    let ui = window();
    if ui.get_dialog_busy() {
        return;
    }
    let mode = ui.get_password_mode();
    let check = match mode {
        PasswordMode::Set => validate_new(&new, &confirm),
        PasswordMode::Change if current.is_empty() => Err("Enter your password."),
        PasswordMode::Change => validate_new(&new, &confirm),
        _ if current.is_empty() => Err("Enter your password."),
        _ => Ok(()),
    };
    if let Err(message) = check {
        ui.set_dialog_error(message.into());
        return;
    }
    ui.set_dialog_error(SharedString::new());
    ui.set_dialog_busy(true);

    if mode == PasswordMode::Backup {
        let data = with(|app| app.backup.clone()).unwrap_or_default();
        background(
            move || vault::decrypt(&data, &current),
            |result| {
                window().set_dialog_busy(false);
                match result {
                    Ok((accounts, _)) => {
                        close_dialog();
                        merge(from_backup(accounts));
                    }
                    Err(error) => window().set_dialog_error(error.message(true).into()),
                }
            },
        );
        return;
    }

    let data = match with(|app| app.vault.as_ref().map(Vault::read)) {
        Some(Ok(data)) => data,
        _ => {
            ui.set_dialog_busy(false);
            ui.set_dialog_error("Could not access the vault. Check the file and try again.".into());
            return;
        }
    };
    background(
        move || {
            if mode != PasswordMode::Set {
                vault::decrypt(&data, &current)?;
            }
            Ok(Key::new(if mode == PasswordMode::Remove {
                ""
            } else {
                &new
            }))
        },
        move |result: Result<Key, VaultError>| {
            let ui = window();
            ui.set_dialog_busy(false);
            let key = match result {
                Ok(key) => key,
                Err(VaultError::WrongPassword) => {
                    ui.set_dialog_error(
                        if mode == PasswordMode::Change {
                            "The current password is incorrect."
                        } else {
                            "The password is incorrect."
                        }
                        .into(),
                    );
                    return;
                }
                Err(error) => return ui.set_dialog_error(error.message(false).into()),
            };
            let stored = with(|app| {
                let accounts = app.accounts.clone();
                app.vault.as_mut().map(|v| v.store(&accounts, key))
            });
            if !matches!(stored, Some(Ok(()))) {
                ui.set_dialog_error("Could not change the vault password.".into());
                return;
            }
            close_dialog();
            ui.set_protected(mode != PasswordMode::Remove);
            notice(match mode {
                PasswordMode::Set => "Vault password set",
                PasswordMode::Remove => "Vault password removed",
                _ => "Vault password updated",
            });
        },
    );
}

fn submit_password(password: String, confirm: String) {
    let ui = window();
    if ui.get_busy() {
        return;
    }
    let exists = ui.get_vault_exists();
    let check = if exists {
        if password.is_empty() {
            Err("Enter your password.")
        } else {
            Ok(())
        }
    } else {
        validate_new(&password, &confirm)
    };
    if let Err(message) = check {
        ui.set_entry_error(message.into());
        return;
    }
    ui.set_entry_error(SharedString::new());
    let data = if exists {
        match with(|app| app.vault.as_ref().map(Vault::read)) {
            Some(Ok(data)) => Some(data),
            _ => {
                ui.set_entry_error(
                    "Could not access the vault. Check the file and try again.".into(),
                );
                return;
            }
        }
    } else {
        None
    };
    ui.set_busy(true);
    background(
        move || match data {
            Some(data) => vault::decrypt(&data, &password),
            None => Ok((Vec::new(), Key::new(&password))),
        },
        move |result| {
            let ui = window();
            ui.set_busy(false);
            match result {
                Ok((accounts, key)) => {
                    let stored = with(|app| {
                        let vault = app.vault.as_mut()?;
                        if exists {
                            vault.unlocked(key);
                            Some(Ok(()))
                        } else {
                            Some(vault.store(&accounts, key))
                        }
                    });
                    match stored {
                        Some(Ok(())) => {
                            ui.set_vault_exists(true);
                            enter(accounts);
                        }
                        _ => ui.set_entry_error(
                            "Could not access the vault. Check the file and try again.".into(),
                        ),
                    }
                }
                Err(error) => ui.set_entry_error(error.message(false).into()),
            }
        },
    );
}

fn create_without_password() {
    let stored = with(|app| app.vault.as_mut().map(|v| v.store(&[], Key::new(""))));
    close_dialog();
    match stored {
        Some(Ok(())) => {
            window().set_vault_exists(true);
            enter(Vec::new());
        }
        _ => notice("Could not access the vault. Check the file and try again."),
    }
}

fn account_action(id: &str, action: &str) {
    let mut accounts = with(|app| app.accounts.clone());
    let Some(index) = accounts.iter().position(|a| a.id == id) else {
        return;
    };
    match action {
        "edit" => open_account_dialog(Some(&accounts[index])),
        "recovery" => open_recovery(&accounts[index]),
        "favorite" => {
            accounts[index].favorite = !accounts[index].favorite;
            save(accounts);
        }
        "up" if index > 0 => {
            accounts.swap(index, index - 1);
            save(accounts);
        }
        "down" if index + 1 < accounts.len() => {
            accounts.swap(index, index + 1);
            save(accounts);
        }
        "remove" => confirm(
            &format!("Remove {}?", accounts[index].name),
            "The account and its setup key will be deleted from this vault.",
            "Remove",
            Pending::Remove(id.to_owned()),
        ),
        _ => {}
    }
}

fn confirm_accepted() {
    let Some(pending) = with(|app| app.pending.take()) else {
        return close_dialog();
    };
    match pending {
        Pending::CreateWithoutPassword => create_without_password(),
        Pending::ExportLinks => {
            close_dialog();
            export_links();
        }
        Pending::Remove(id) => {
            close_dialog();
            let accounts = with(|app| {
                app.accounts
                    .iter()
                    .filter(|a| a.id != id)
                    .cloned()
                    .collect()
            });
            save(accounts);
        }
    }
}

fn lock() {
    let protected = with(|app| match app.vault.as_mut() {
        Some(vault) if vault.is_protected() => {
            vault.lock();
            app.accounts.clear();
            app.shown.clear();
            app.rows.set_vec(Vec::new());
            true
        }
        _ => false,
    });
    if !protected {
        return;
    }
    clear_clipboard();
    let ui = window();
    ui.set_dialog(DialogKind::None);
    ui.set_notice_shown(false);
    ui.set_query(SharedString::new());
    ui.set_page(Page::Accounts);
    ui.set_entry_error(SharedString::new());
    ui.set_vault_exists(true);
    ui.set_screen(Screen::Entry);
}

fn main() -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    let rows = Rc::new(VecModel::default());
    ui.set_accounts(ModelRc::from(rows.clone()));
    APP.with(|app| {
        *app.borrow_mut() = Some(App {
            ui: ui.as_weak(),
            vault: None,
            accounts: Vec::new(),
            rows,
            shown: Vec::new(),
            now: 0,
            clipboard: None,
            copied: None,
            clipboard_timer: Timer::default(),
            notice_timer: Timer::default(),
            pending: None,
            editing: None,
            backup: None,
        });
    });

    ui.on_submit_password(|password, confirm| submit_password(password.into(), confirm.into()));
    ui.on_continue_without_password(|| {
        confirm(
            "Continue without a password?",
            "Your codes will open without a password. Anyone who can use this device or copy \
             the vault file can see them. You can set a password later in Vault settings.",
            "Continue",
            Pending::CreateWithoutPassword,
        )
    });
    ui.on_choose_folder(|| {
        if let Some(dir) = file_dialog("Open vault folder").pick_folder() {
            open_vault(&dir.join(VAULT_FILE));
        }
    });
    ui.on_retry(|| {
        window().set_startup_error(SharedString::new());
        if with(|app| app.vault.is_some()) {
            open_without_password();
        } else {
            open_vault(&start_path());
        }
    });
    ui.on_search_changed(refresh);
    ui.on_page_changed(refresh);
    ui.on_add_account(|| open_account_dialog(None));
    ui.on_copy_code(|id| copy_code(&id));
    ui.on_account_action(|id, action| account_action(&id, &action));
    ui.on_save_account(save_account);
    ui.on_read_qr_image(read_qr_image);
    ui.on_import_links(import_links);
    ui.on_import_backup(import_backup);
    ui.on_save_backup(save_backup);
    ui.on_export_links(|| {
        confirm(
            "Export setup links?",
            "Anyone who opens this text file can generate codes for these accounts.",
            "Export",
            Pending::ExportLinks,
        )
    });
    ui.on_open_password(|mode| {
        let ui = window();
        ui.set_password_mode(mode);
        ui.set_dialog_error(SharedString::new());
        ui.set_dialog_busy(false);
        ui.set_dialog(DialogKind::Password);
    });
    ui.on_submit_dialog_password(|current, new, confirm| {
        submit_dialog_password(current.into(), new.into(), confirm.into())
    });
    ui.on_recovery_add(|| add_recovery_codes(&window().get_recovery_input()));
    ui.on_recovery_import(import_recovery_codes);
    ui.on_recovery_save(save_recovery_codes);
    ui.on_recovery_copy(|index| copy_recovery_code(index as usize));
    ui.on_recovery_toggle(|index| {
        update_recovery(|codes| {
            if let Some(code) = codes.get_mut(index as usize) {
                code.used = !code.used;
            }
        });
    });
    ui.on_recovery_delete(|index| {
        update_recovery(|codes| {
            if (index as usize) < codes.len() {
                codes.remove(index as usize);
            }
        });
    });
    ui.on_confirm_accepted(confirm_accepted);
    ui.on_dialog_cancelled(close_dialog);
    ui.on_lock(lock);

    open_vault(&start_path());

    let ticker = Timer::default();
    ticker.start(TimerMode::Repeated, Duration::from_millis(250), tick);

    let result = ui.run();
    clear_clipboard();
    result
}

fn start_path() -> PathBuf {
    std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(default_vault_path)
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
    fn groups_code_digits() {
        assert_eq!(format_code("123456"), "123 456");
        assert_eq!(format_code("1234567"), "1234 567");
        assert_eq!(format_code("123456789"), "12345 6789");
    }
}
