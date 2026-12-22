//! Copying codes and keys: kept out of clipboard history and cloud sync, and cleared
//! after a while.

use crate::*;

/// Copies text without it entering clipboard history or, on Windows, the cloud clipboard.
pub(crate) fn set_private_text(clipboard: &mut arboard::Clipboard, text: String) -> bool {
    let set = clipboard.set();
    #[cfg(windows)]
    let set = {
        use arboard::SetExtWindows;
        set.exclude_from_history().exclude_from_cloud()
    };
    #[cfg(target_os = "macos")]
    let set = {
        use arboard::SetExtApple;
        set.exclude_from_history()
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let set = {
        use arboard::SetExtLinux;
        set.exclude_from_history()
    };
    set.text(text).is_ok()
}

/// Copies a secret to the clipboard and clears it again after 30 seconds.
pub(crate) fn copy_to_clipboard(text: String) -> bool {
    with(|app| {
        if app.clipboard.is_none() {
            app.clipboard = arboard::Clipboard::new().ok();
        }
        let ok = app
            .clipboard
            .as_mut()
            .is_some_and(|c| set_private_text(c, text.clone()));
        if ok {
            app.copied = Some(zeroize::Zeroizing::new(text));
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
pub(crate) fn clear_clipboard() {
    with(|app| {
        app.clipboard_timer.stop();
        let (Some(code), Some(clipboard)) = (app.copied.take(), app.clipboard.as_mut()) else {
            return;
        };
        let text = clipboard.get_text().map(zeroize::Zeroizing::new);
        if text.is_ok_and(|text| *text == *code) {
            let _ = clipboard.clear();
        }
    });
}
