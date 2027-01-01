#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod capture;
mod clipboard;
mod dedupe;
mod dialogs;
mod files;
mod graphics;
mod icons;
mod imports;
mod instance;
mod location;
mod otp;
mod protect;
mod recovery;
mod reorder;
mod update;
mod vault;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

use files::{
    export_links, file_dialog, from_backup, import_backup, import_links, read_limited, save_backup,
};
use location::{
    Settings, VAULT_FILE, absolute, change_setting, save_window_size, start_path, update_dir,
};
use otp::{Account, Algorithm, Kind, MAX_COUNTER, Spec};
use recovery::{
    add_recovery_codes, copy_recovery_code, import_recovery_codes, open_recovery,
    save_recovery_codes, update_recovery,
};
use vault::{Key, Vault, VaultError};

slint::include_modules!();

// The app's parts. They share the imports above and the helpers below through
// `use crate::*`.
use accounts::*;
use clipboard::*;
use dialogs::*;
use update::{check_for_update, install_update, open_release_page};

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
    /// The account shown in each row.
    shown: Vec<String>,
    now: u64,
    clipboard: Option<arboard::Clipboard>,
    copied: Option<zeroize::Zeroizing<String>>,
    /// The last code generated for each counter-based account this session.
    counter_codes: HashMap<String, String>,
    /// Accounts whose code was clicked, with the time until which it stays on screen.
    revealed: HashMap<String, u64>,
    auto_copy: bool,
    /// A newer build found on GitHub.
    release: Option<update::Release>,
    clipboard_timer: Timer,
    notice_timer: Timer,
    pending: Option<Pending>,
    editing: Option<String>,
    backup: Option<String>,
    /// When `auto_lock` last ran, to notice that the computer slept in between.
    checked: u64,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Set when the add-account dialog closes, to stop waiting for a screen snip.
static SCAN_CANCELLED: AtomicBool = AtomicBool::new(false);

/// When the window last had keyboard or mouse input, in Unix seconds.
static LAST_INPUT: AtomicU64 = AtomicU64::new(0);
/// Seconds without input before a protected vault locks; 0 never locks.
static LOCK_AFTER: AtomicU64 = AtomicU64::new(0);
/// A gap between two checks longer than this means the computer slept, and a vault set
/// to lock after inactivity locks.
const SLEEP_SECONDS: u64 = 120;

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

/// Opens a dialog whose contents are set, without an earlier error or busy state.
fn open_dialog(kind: DialogKind) {
    let ui = window();
    ui.set_dialog_error(SharedString::new());
    ui.set_dialog_busy(false);
    ui.set_dialog(kind);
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
    // Don't keep a typed or shown setup key, or recovery codes, around.
    ui.set_account_key(SharedString::new());
    ui.set_recovery_input(SharedString::new());
    ui.set_recovery_codes(ModelRc::default());
    ui.set_secret_key(SharedString::new());
    ui.set_secret_link(SharedString::new());
    ui.set_secret_qr(slint::Image::default());
    ui.set_account_preview(SharedString::new());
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
    LAST_INPUT.store(unix_now(), Ordering::Relaxed);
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

/// Restores the window and asks the system to bring it to the front.
fn raise_window() {
    use slint::winit_030::WinitWindowAccessor;
    let ui = window();
    ui.window().set_minimized(false);
    ui.window().with_winit_window(|window| {
        // Also when Slint didn't notice that the window was minimized.
        window.set_minimized(false);
        window.focus_window();
    });
}

/// Minimizes the window from its title bar. Not with Slint's own property: Wayland doesn't
/// tell when the window is back, so Slint would ignore the button from then on.
fn minimize_window() {
    use slint::winit_030::WinitWindowAccessor;
    window()
        .window()
        .with_winit_window(|window| window.set_minimized(true));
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
                ui.set_entry_error(VaultError::Io.message(false).into());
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
                            Some(vault.create(key))
                        }
                    });
                    match stored {
                        Some(Ok(())) => {
                            ui.set_vault_exists(true);
                            enter(accounts);
                        }
                        _ if !exists && vault_appeared() => {}
                        _ => ui.set_entry_error(VaultError::Io.message(false).into()),
                    }
                }
                Err(error) => ui.set_entry_error(error.message(false).into()),
            }
        },
    );
}

/// Shows the lock screen of a vault file that was put in the folder while the app offered
/// to create one, such as by a sync program. Returns false when there is none.
fn vault_appeared() -> bool {
    if !with(|app| app.vault.as_ref().is_some_and(Vault::exists)) {
        return false;
    }
    window().set_vault_exists(true);
    notice("A vault was added to this folder in the meantime. Open it, or choose another folder.");
    open_without_password();
    true
}

fn create_without_password() {
    let stored = with(|app| app.vault.as_mut().map(|v| v.create(Key::new(""))));
    close_dialog();
    match stored {
        Some(Ok(())) => {
            window().set_vault_exists(true);
            enter(Vec::new());
        }
        _ if vault_appeared() => {}
        _ => notice(VaultError::Io.message(false)),
    }
}

fn lock() {
    let protected = with(|app| match app.vault.as_mut() {
        Some(vault) if vault.is_protected() => {
            vault.lock();
            app.accounts.clear();
            app.shown.clear();
            app.counter_codes.clear();
            app.revealed.clear();
            protect::clear();
            icons::clear();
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

/// Locks a protected vault once it has had no input for the chosen time, or when the
/// computer slept. Waits while a background job is running.
fn auto_lock() {
    let now = unix_now();
    let ui = window();
    let busy = ui.get_busy() || ui.get_dialog_busy() || ui.get_scanning();
    let limit = LOCK_AFTER.load(Ordering::Relaxed);
    let idle = now.saturating_sub(LAST_INPUT.load(Ordering::Relaxed));
    let due = with(|app| {
        let open = app
            .vault
            .as_ref()
            .is_some_and(|v| v.is_unlocked() && v.is_protected());
        let slept = app.checked != 0 && now.saturating_sub(app.checked) > limit.min(SLEEP_SECONDS);
        let due = limit > 0 && open && (idle >= limit || slept);
        // Remember a sleep until the vault can be locked.
        if !(due && busy) {
            app.checked = now;
        }
        due && !busy
    });
    if due {
        // Don't leave a dialog's contents, such as a setup key, behind the lock screen.
        close_dialog();
        lock();
    }
}

/// Prepares the window for the app's own title bar, where hiding the system's with
/// `no-frame` is not all there is to do.
fn window_frame() -> Result<(), slint::PlatformError> {
    #[cfg(target_os = "macos")]
    {
        use slint::winit_030::winit::platform::macos::WindowAttributesExtMacOS;
        // Keeps the system's round buttons, over the app's bar.
        slint::BackendSelector::new()
            .with_winit_window_attributes_hook(|window| {
                window
                    .with_titlebar_transparent(true)
                    .with_title_hidden(true)
                    .with_fullsize_content_view(true)
            })
            .select()?;
    }
    #[cfg(windows)]
    {
        use slint::winit_030::winit::platform::windows::{
            CornerPreference, WindowAttributesExtWindows,
        };
        // Windows 11 rounds the corners of windows with its own title bar only, unless asked.
        slint::BackendSelector::new()
            .with_winit_window_attributes_hook(|window| {
                window.with_corner_preference(CornerPreference::Round)
            })
            .select()?;
    }
    Ok(())
}

fn main() -> Result<(), slint::PlatformError> {
    // Only one copy runs: a second one brings the first to the front and exits.
    let after_update = std::env::args_os().any(|arg| arg == update::AFTER_UPDATE);
    let listener = match instance::start(after_update) {
        instance::Start::AlreadyRunning => return Ok(()),
        instance::Start::First(listener) => listener,
    };
    update::clean_up(&update_dir());
    window_frame()?;
    let ui = AppWindow::new()?;
    let settings = Settings::load();
    settings.apply(&ui);
    if settings.start_minimized || std::env::args_os().any(|arg| arg == "--minimized") {
        // Minimizing a window that isn't shown yet is ignored, so wait until it is.
        let ui = ui.as_weak();
        let _ = slint::invoke_from_event_loop(move || {
            Timer::single_shot(Duration::from_millis(300), move || {
                if let Some(ui) = ui.upgrade() {
                    ui.window().set_minimized(true);
                }
            });
        });
    }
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
            counter_codes: HashMap::new(),
            revealed: HashMap::new(),
            release: None,
            auto_copy: settings.copy_automatically,
            clipboard_timer: Timer::default(),
            notice_timer: Timer::default(),
            pending: None,
            editing: None,
            backup: None,
            checked: 0,
        });
    });
    LOCK_AFTER.store(settings.lock_after_seconds(), Ordering::Relaxed);
    LAST_INPUT.store(unix_now(), Ordering::Relaxed);
    // Keys, clicks, scrolling and pointer moves count as activity for Lock after inactivity.
    {
        use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
        ui.window().on_winit_window_event(|_, event| {
            if matches!(
                event,
                WindowEvent::KeyboardInput { .. }
                    | WindowEvent::MouseInput { .. }
                    | WindowEvent::MouseWheel { .. }
                    | WindowEvent::CursorMoved { .. }
                    | WindowEvent::Touch(_)
            ) {
                LAST_INPUT.store(unix_now(), Ordering::Relaxed);
            }
            EventResult::Propagate
        });
    }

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
    ui.on_theme_changed(|choice| change_setting(|s| s.set_theme_choice(choice)));
    ui.on_always_on_top_changed(|on| change_setting(|s| s.always_on_top = on));
    ui.on_check_updates_changed(|on| change_setting(|s| s.check_for_updates = on));
    ui.on_start_minimized_changed(|on| change_setting(|s| s.start_minimized = on));
    ui.on_check_for_updates(|| check_for_update(false));
    ui.on_icon_search_changed(icons::search_changed);
    ui.on_icon_chosen(|choice| icons::chosen(&choice));
    ui.on_install_update(install_update);
    ui.on_open_release_page(open_release_page);
    ui.on_dismiss_update(|| window().set_update_available(false));
    ui.on_open_page(|page| update::open_page(&page));
    ui.on_minimize_window(minimize_window);
    ui.on_copy_secret_key(|| {
        let key: String = window().get_secret_key().split_whitespace().collect();
        notice(if copy_to_clipboard(key) {
            "Setup key copied"
        } else {
            "Could not copy the key."
        });
    });
    ui.on_copy_secret_link(|| {
        notice(if copy_to_clipboard(window().get_secret_link().into()) {
            "Setup link copied"
        } else {
            "Could not copy the link."
        });
    });
    ui.on_auto_copy_changed(|on| {
        with(|app| app.auto_copy = on);
        change_setting(|s| s.copy_automatically = on);
    });
    ui.window().on_close_requested({
        let ui = ui.as_weak();
        move || {
            if let Some(ui) = ui.upgrade() {
                save_window_size(&ui);
            }
            slint::CloseRequestResponse::HideWindow
        }
    });
    ui.on_search_changed(refresh);
    ui.on_page_changed(refresh);
    ui.on_add_account(|| open_account_dialog(None));
    ui.on_activate_code(|id| activate(&id));
    ui.on_copy_code(|id| copy_code(&id));
    ui.on_verify_account(verify_account);
    ui.on_card_size_changed(|choice| change_setting(|s| s.set_card_size_choice(choice)));
    ui.on_auto_lock_changed(|choice| {
        let mut chosen = Settings::default();
        chosen.set_auto_lock_choice(choice);
        LOCK_AFTER.store(chosen.lock_after_seconds(), Ordering::Relaxed);
        LAST_INPUT.store(unix_now(), Ordering::Relaxed);
        change_setting(|s| s.set_auto_lock_choice(choice));
    });
    ui.on_scan_screen(scan_screen);
    // Menu actions run once the menu has closed: closing it gives keyboard focus back to
    // the card list, which would take it from a dialog the action opens.
    ui.on_account_action(|id, action| {
        let (id, action) = (id.to_string(), action.to_string());
        Timer::single_shot(Duration::ZERO, move || account_action(&id, &action));
    });
    ui.on_move_account(|id, to| move_account(&id, usize::try_from(to).unwrap_or(0)));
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
        window().set_password_mode(mode);
        open_dialog(DialogKind::Password);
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
    ui.on_dialog_cancelled(|| {
        SCAN_CANCELLED.store(true, Ordering::Relaxed);
        close_dialog();
    });
    ui.on_lock(lock);

    if let Some(listener) = listener {
        instance::listen(listener, || {
            let _ = slint::invoke_from_event_loop(raise_window);
        });
    }

    open_vault(&start_path());
    if after_update {
        notice("The app was updated");
    }
    if settings.check_for_updates && update::enabled() {
        Timer::single_shot(Duration::from_secs(3), || check_for_update(true));
    }

    let ticker = Timer::default();
    ticker.start(TimerMode::Repeated, Duration::from_millis(250), || {
        auto_lock();
        tick();
    });

    let result = ui.run();
    clear_clipboard();
    result
}
