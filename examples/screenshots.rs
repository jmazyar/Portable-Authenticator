//! Renders the UI off-screen and saves PNG screenshots at 2x scale.
//!
//! `cargo run --example screenshots -- <folder> [name...]` saves the named screens, or all
//! of them: unlock, create, accounts, narrow, settings, add-account, change-password,
//! confirm, recovery, empty. It uses the app's own software renderer, so no display is needed.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ModelRc, PhysicalSize, Rgb8Pixel, VecModel};

slint::include_modules!();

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

fn account(title: &str, subtitle: &str, code: &str, favorite: bool, tone: i32) -> AccountRow {
    AccountRow {
        id: title.into(),
        title: title.into(),
        subtitle: subtitle.into(),
        initial: title[..1].into(),
        code: code.into(),
        timed: !code.is_empty(),
        period: 30,
        remaining: 18,
        counter: "12".into(),
        favorite,
        tone,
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
    ui.show().unwrap();
    let shot = |name: &str, width: u32, height: u32| {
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
        account("Cloud console", "alex.admin", "907 118", false, 2),
        account("Bank", "Personal", "2256 0896", true, 3),
        account("VPN", "HOTP", "", false, 1),
        account("Password manager", "alex", "771 204", false, 0),
    ]));
    ui.set_accounts(ModelRc::from(accounts.clone()));
    ui.set_account_count(6);
    ui.set_protected(true);
    ui.set_vault_path("D:\\Portable Authenticator\\authenticator.vault".into());
    ui.set_screen(Screen::Workspace);
    shot("accounts", 1040, 720);

    ui.set_notice("Code copied".into());
    ui.set_notice_shown(true);
    shot("narrow", 420, 760);
    ui.set_notice_shown(false);

    ui.set_page(Page::Settings);
    shot("settings", 1040, 720);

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

    ui.set_dialog(DialogKind::None);
    accounts.set_vec(Vec::new());
    ui.set_page(Page::Favorites);
    shot("empty", 1040, 720);
}
