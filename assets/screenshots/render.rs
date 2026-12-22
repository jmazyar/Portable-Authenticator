//! Renders the UI off-screen and saves PNG screenshots at 2x scale.
//!
//! `cargo run --example screenshots -- <folder> [name...]` saves the named
//! screens, or all of them; the names are the `shot(...)` calls below. `min-*` shots use
//! the smallest window size and `narrow-*` shots its width, to catch cropped controls.
//! The Build/Release workflow runs it for Update README screenshots, and commits the
//! images once the checks pass. It uses the app's own software renderer, so no display is
//! needed.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ModelRc, PhysicalSize, Rgb8Pixel, VecModel};

slint::include_modules!();

// The window's minimum size, from ui/app.slint.
const MIN_WIDTH: u32 = 360;
const MIN_HEIGHT: u32 = 480;
const SCALE: f32 = 2.0;

struct Offscreen {
    window: Rc<MinimalSoftwareWindow>,
    start: Instant,
}

impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
}

// The app's own drawing code: the icon pack and QR codes.
#[path = "../../src/graphics.rs"]
mod graphics;
use graphics::{PACK, qr_image, service_icon};

/// The pack icon named like `title`, as the app finds it from an account's issuer.
fn service(title: &str) -> Option<ServiceIcon> {
    let key: String = title.to_lowercase().replace(' ', "");
    PACK.iter()
        .find(|(slug, ..)| *slug == key)
        .map(service_icon)
}

fn account(title: &str, subtitle: &str, code: &str, favorite: bool, tone: i32) -> AccountRow {
    let service = service(title);
    AccountRow {
        id: title.into(),
        title: title.into(),
        subtitle: subtitle.into(),
        initial: title[..1].into(),
        code: code.into(),
        // Dots stand for a code that is hidden until clicked.
        visible: !code.is_empty() && !code.starts_with('•'),
        always_show: favorite,
        locked: false,
        timed: !code.is_empty(),
        period: 30,
        remaining: 18,
        next: "".into(),
        counter: "12".into(),
        favorite,
        tone,
        icon: Default::default(),
        has_icon: false,
        has_service: service.is_some(),
        service: service.unwrap_or_default(),
        recovery_count: if favorite { 8 } else { 0 },
        can_up: true,
        can_down: true,
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().unwrap_or_else(|| "screenshots".into()));
    let wanted: Vec<String> = args.collect();
    std::fs::create_dir_all(&out).unwrap();

    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Offscreen {
        window: window.clone(),
        start: Instant::now(),
    }))
    .unwrap();
    window.dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: SCALE,
    });

    let ui = AppWindow::new().unwrap();
    ui.global::<Theme>().set_mode(ThemeMode::Dark);
    ui.set_theme_choice(2);
    ui.set_version("Version 1.0.0".into());
    ui.show().unwrap();
    // Every screen's name, to report names that match none of them.
    let known = std::cell::RefCell::new(Vec::<String>::new());
    let shot = |name: &str, width: u32, height: u32| {
        known.borrow_mut().push(name.to_owned());
        if !wanted.is_empty() && !wanted.iter().any(|w| w == name) {
            return;
        }
        let width = (width as f32 * SCALE) as u32;
        let height = (height as f32 * SCALE) as u32;
        window.set_size(PhysicalSize::new(width, height));
        // Let animations settle.
        for _ in 0..4 {
            slint::platform::update_timers_and_animations();
            std::thread::sleep(Duration::from_millis(120));
        }
        window.request_redraw();
        let mut buffer = vec![Rgb8Pixel::default(); (width * height) as usize];
        window.draw_if_needed(|renderer| {
            renderer.render(&mut buffer, width as usize);
        });
        let bytes: Vec<u8> = buffer.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
        let path = out.join(format!("{name}.png"));
        image::RgbImage::from_raw(width, height, bytes)
            .unwrap()
            .save(&path)
            .unwrap();
        println!("{}", path.display());
    };

    ui.set_screen(Screen::Entry);
    ui.set_vault_exists(true);
    shot("unlock", 1040, 720);

    ui.set_vault_exists(false);
    ui.set_entry_error("The passwords do not match.".into());
    shot("create", 1040, 720);
    ui.set_entry_error("".into());

    let accounts = Rc::new(VecModel::from(vec![
        account("GitHub", "octocat", "482 913", true, 0),
        account("Work email", "alex@example.com", "324 550", false, 1),
        account("Cloudflare", "alex.admin", "••• •••", false, 2),
        account("Bank", "Personal", "2256 0896", true, 3),
        account("VPN", "HOTP", "", false, 1),
        account("Bitwarden", "alex", "••• •••", false, 0),
    ]));
    ui.set_accounts(ModelRc::from(accounts.clone()));
    ui.set_account_count(6);
    ui.set_protected(true);
    ui.set_vault_path(
        "D:\\Portable Authenticator\\Portable Authenticator Data\\authenticator.vault".into(),
    );
    ui.set_screen(Screen::Workspace);
    shot("accounts", 1040, 720);

    ui.set_notice("Code copied".into());
    ui.set_notice_shown(true);
    shot("narrow", 420, 760);
    ui.set_notice_shown(false);

    ui.set_page(Page::Settings);
    // Tall enough for the whole page, so the README shows every option.
    shot("settings", 1040, 1480);

    ui.set_page(Page::Accounts);
    ui.set_account_editing(false);
    ui.set_account_advanced(true);
    ui.set_account_period("30".into());
    ui.set_dialog(DialogKind::Account);
    shot("add-account", 1040, 800);

    ui.set_password_mode(PasswordMode::Change);
    ui.set_dialog_error("The current password is incorrect.".into());
    ui.set_dialog(DialogKind::Password);
    shot("change-password", 1040, 720);

    ui.set_dialog_error("".into());
    ui.set_confirm_title("Remove GitHub?".into());
    ui.set_confirm_detail("The account and its setup key will be deleted from this vault.".into());
    ui.set_confirm_action("Remove".into());
    ui.set_dialog(DialogKind::Confirm);
    shot("confirm", 1040, 720);

    ui.set_recovery_account("GitHub · octocat".into());
    let codes = [
        "4f2a1-9c7d3",
        "b81e0-67d2a",
        "e3c95-0a4f1",
        "72db6-c18e9",
        "a09f4-5e3b2",
    ];
    ui.set_recovery_codes(ModelRc::new(VecModel::from(
        codes
            .iter()
            .enumerate()
            .map(|(i, code)| RecoveryRow {
                code: (*code).into(),
                used: i < 2,
            })
            .collect::<Vec<_>>(),
    )));
    ui.set_recovery_status("3 of 5 codes left.".into());
    ui.set_dialog(DialogKind::Recovery);
    shot("recovery", 1040, 800);

    ui.set_secret_account("GitHub · octocat".into());
    ui.set_secret_key("JBSW Y3DP EHPK 3PXP JBSW Y3DP EHPK 3PXP".into());
    ui.set_secret_qr(
        qr_image(
            "otpauth://totp/GitHub:octocat?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP&issuer=GitHub",
        )
        .unwrap(),
    );
    ui.set_dialog(DialogKind::Secret);
    shot("secret", 1040, 800);

    let choices: Vec<ServiceIcon> = PACK.iter().filter_map(|(slug, ..)| service(slug)).collect();
    ui.set_icon_account("GitHub".into());
    ui.set_icon_current("".into());
    ui.set_auto_icon(service("github").unwrap());
    ui.set_has_auto_icon(true);
    ui.set_icon_choices(ModelRc::new(VecModel::from(choices)));
    ui.set_dialog(DialogKind::Icon);
    shot("icon-picker", 1040, 800);
    shot("min-icon-picker", MIN_WIDTH, MIN_HEIGHT);
    ui.set_dialog(DialogKind::Secret);

    // Every screen at the smallest window size, to catch cropped controls.
    let (min_width, min_height) = (MIN_WIDTH, MIN_HEIGHT);
    // Dialogs scroll at the minimum height; a tall shot shows all of one at the minimum width.
    shot("narrow-secret", min_width, 900);
    ui.set_dialog(DialogKind::Account);
    shot("narrow-add-account", min_width, 1000);
    ui.set_dialog(DialogKind::Recovery);
    shot("narrow-recovery", min_width, 1000);
    ui.set_page(Page::Settings);
    ui.set_dialog(DialogKind::None);
    shot("narrow-settings", min_width, 1850);
    ui.set_page(Page::Accounts);
    ui.set_dialog(DialogKind::Secret);
    shot("min-secret", min_width, min_height);
    ui.set_dialog(DialogKind::Recovery);
    shot("min-recovery", min_width, min_height);
    ui.set_dialog(DialogKind::Account);
    shot("min-add-account", min_width, min_height);
    ui.set_dialog(DialogKind::Password);
    shot("min-password", min_width, min_height);
    ui.set_dialog(DialogKind::Confirm);
    shot("min-confirm", min_width, min_height);
    ui.set_dialog(DialogKind::None);
    ui.set_update_version("1.1.0".into());
    shot("min-accounts", min_width, min_height);
    ui.set_page(Page::Settings);
    ui.set_update_status("Version 1.1.0 is available.".into());
    shot("min-settings", min_width, min_height);
    shot("settings-update", 1040, 720);
    ui.set_update_version("".into());
    ui.set_update_status("".into());
    ui.set_page(Page::Accounts);
    ui.set_screen(Screen::Entry);
    shot("min-unlock", min_width, min_height);
    ui.set_screen(Screen::Workspace);

    // Card sizes, and a key checked with Verify.
    ui.set_card_size(0);
    shot("cards-small", 1040, 720);
    shot("min-cards-small", min_width, min_height);
    ui.set_card_size(2);
    shot("cards-large", 1040, 720);
    // The longest code first, to see that it fits at the smallest width.
    use slint::Model;
    let all: Vec<AccountRow> = accounts.iter().collect();
    accounts.set_vec(all.iter().rev().cloned().collect::<Vec<_>>());
    accounts.set_row_data(0, account("Bank", "Personal", "2256 0896", true, 3));
    shot("min-cards-large", min_width, min_height);
    // A code in its last seconds, with the next one beside it, at each card size.
    let mut expiring = account("Bank", "Personal", "2256 0896", true, 3);
    expiring.remaining = 4;
    expiring.next = "7391 0452".into();
    accounts.set_row_data(0, expiring);
    shot("min-cards-large-next", min_width, min_height);
    ui.set_card_size(1);
    shot("min-cards-next", min_width, min_height);
    ui.set_card_size(0);
    shot("min-cards-small-next", min_width, min_height);
    ui.set_card_size(2);
    accounts.set_vec(all);
    ui.set_card_size(1);
    ui.set_account_advanced(false);
    ui.set_account_key("JBSWY3DPEHPK3PXP".into());
    ui.set_account_name("octocat".into());
    // Let the key's change handler run, which clears an earlier result.
    slint::platform::update_timers_and_animations();
    ui.set_account_preview("Key is valid. Current code: 482 913".into());
    ui.set_dialog(DialogKind::Account);
    shot("add-account-verified", 1040, 720);
    shot("min-add-account-verified", min_width, 700);
    ui.set_dialog(DialogKind::None);
    ui.set_account_preview("".into());
    ui.set_account_key("".into());
    ui.set_account_name("".into());

    // Editing a counter-based account shows its counter.
    ui.set_account_editing(true);
    ui.set_account_name("alex".into());
    ui.set_account_issuer("VPN".into());
    ui.set_account_kind(1);
    ui.set_account_counter("12".into());
    ui.set_dialog(DialogKind::Account);
    shot("edit-counter", 1040, 720);
    shot("min-edit-counter", min_width, min_height);
    ui.set_dialog(DialogKind::None);
    ui.set_account_editing(false);
    ui.set_account_kind(0);
    ui.set_account_name("".into());
    ui.set_account_issuer("".into());

    ui.set_dialog(DialogKind::None);
    ui.global::<Theme>().set_mode(ThemeMode::Light);
    ui.set_theme_choice(1);
    ui.set_page(Page::Settings);
    shot("settings-light", 1040, 720);
    ui.set_page(Page::Accounts);
    shot("accounts-light", 1040, 720);
    ui.set_screen(Screen::Entry);
    shot("unlock-light", 1040, 720);
    ui.set_screen(Screen::Workspace);
    ui.global::<Theme>().set_mode(ThemeMode::Dark);
    ui.set_theme_choice(2);

    accounts.set_vec(Vec::new());
    ui.set_page(Page::Favorites);
    shot("empty", 1040, 720);

    let known = known.into_inner();
    let unknown: Vec<&String> = wanted.iter().filter(|w| !known.contains(*w)).collect();
    if !unknown.is_empty() {
        eprintln!(
            "No screen is named {unknown:?}. The names are: {}",
            known.join(" ")
        );
        std::process::exit(1);
    }
}
