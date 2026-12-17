//! The account cards: building their rows, showing and copying codes, saving, and
//! the actions of each card's menu.

use crate::*;

pub(crate) fn tone(account: &Account) -> i32 {
    let sum: u32 = account
        .title()
        .to_lowercase()
        .encode_utf16()
        .map(u32::from)
        .sum();
    (sum % 4) as i32
}

/// Splits a code in two halves, "123 456". Counts characters, as hidden codes are dots.
pub(crate) fn format_code(code: &str) -> SharedString {
    let half = code.chars().count().div_ceil(2);
    let split = code.char_indices().nth(half).map_or(code.len(), |(i, _)| i);
    format!("{} {}", &code[..split], &code[split..]).into()
}

pub(crate) fn remaining(account: &Account, now: u64) -> i32 {
    match account.kind {
        Kind::Totp => (account.period - now % account.period).min(i32::MAX as u64) as i32,
        Kind::Hotp => 0,
    }
}

/// Whether a card shows its code: time-based accounts set to always show it, and any
/// account for a few seconds after it is clicked.
pub(crate) fn visible(app: &App, account: &Account, now: u64) -> bool {
    (account.kind == Kind::Totp && account.always_show)
        || app
            .revealed
            .get(&account.id)
            .is_some_and(|until| *until > now)
}

pub(crate) fn row(
    app: &App,
    account: &Account,
    index: usize,
    total: usize,
    now: u64,
) -> AccountRow {
    let locked = account.locked.is_some();
    let account = &*protect::view(account);
    let title = account.title();
    let shown = visible(app, account, now);
    let (icon, service) = icons::look(account);
    let code = match account.kind {
        Kind::Totp if shown => format_code(&account.code(now)),
        // Dots in place of a hidden code keep the card's layout.
        Kind::Totp => format_code(&"•".repeat(account.digits as usize)),
        Kind::Hotp if shown => app
            .counter_codes
            .get(&account.id)
            .map(|c| format_code(c))
            .unwrap_or_default(),
        Kind::Hotp => SharedString::new(),
    };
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
        code,
        visible: shown,
        always_show: account.always_show,
        locked,
        timed: account.kind == Kind::Totp,
        period: account.period.min(i32::MAX as u64) as i32,
        remaining: remaining(account, now),
        // A protected account's counter is encrypted until its password is entered.
        counter: if locked && account.secret.is_empty() {
            "•••".into()
        } else {
            account.counter.to_string().into()
        },
        favorite: account.favorite,
        tone: tone(account),
        has_icon: icon.is_some(),
        icon: icon.unwrap_or_default(),
        has_service: service.is_some(),
        service: service.unwrap_or_default(),
        recovery_count: account.recovery.iter().filter(|c| !c.used).count() as i32,
        can_up: index > 0,
        can_down: index + 1 < total,
    }
}

/// Rebuilds the visible rows after the accounts, page or search change.
pub(crate) fn refresh() {
    let ui = window();
    let favorites = ui.get_page() == Page::Favorites;
    let query = ui.get_query().trim().to_lowercase();
    with(|app| {
        let now = unix_now();
        app.now = now;
        let total = app.accounts.len();
        let mut rows = Vec::new();
        let mut shown = Vec::new();
        for (index, account) in app.accounts.iter().enumerate() {
            let text = format!("{} {}", account.name, account.issuer).to_lowercase();
            if (favorites && !account.favorite) || !text.contains(&query) {
                continue;
            }
            rows.push(row(app, account, index, total, now));
            shown.push(account.id.clone());
        }
        app.shown = shown;
        app.rows.set_vec(rows);
    });
    ui.set_account_count(with(|app| app.accounts.len()) as i32);
}

/// Redraws one account's card.
pub(crate) fn update_card(id: &str) {
    with(|app| {
        let now = unix_now();
        let Some(index) = app.shown.iter().position(|s| s == id) else {
            return;
        };
        let total = app.accounts.len();
        if let Some((position, account)) = app.accounts.iter().enumerate().find(|(_, a)| a.id == id)
        {
            let data = row(app, account, position, total, now);
            app.rows.set_row_data(index, data);
        }
    });
}

/// Once a second: updates the countdowns and codes on screen, and hides codes whose few
/// seconds are up.
pub(crate) fn tick() {
    let now = unix_now();
    with(|app| {
        if app.now == now {
            return;
        }
        app.now = now;
        app.revealed.retain(|_, until| *until > now);
        // Drop decrypted secrets once their code is hidden and their dialog closed.
        protect::retain(|id| app.revealed.contains_key(id) || app.editing.as_deref() == Some(id));
        let total = app.accounts.len();
        for (index, id) in app.shown.iter().enumerate() {
            let Some(current) = app.rows.row_data(index) else {
                continue;
            };
            // A hidden code has nothing to count down. A protected account's card can still
            // change, when its decrypted copy is dropped.
            if !current.visible && !current.locked && !app.revealed.contains_key(id) {
                continue;
            }
            let Some((position, account)) =
                app.accounts.iter().enumerate().find(|(_, a)| &a.id == id)
            else {
                continue;
            };
            let data = row(app, account, position, total, now);
            if current != data {
                app.rows.set_row_data(index, data);
            }
        }
    });
}

pub(crate) fn find_account(id: &str) -> Option<Account> {
    with(|app| app.accounts.iter().find(|a| a.id == id).cloned())
}

/// Changes one account and saves the vault. Returns false when nothing was saved.
pub(crate) fn change_account(id: &str, change: impl FnOnce(&mut Account)) -> bool {
    let mut accounts = with(|app| app.accounts.clone());
    let Some(account) = accounts.iter_mut().find(|a| a.id == id) else {
        return false;
    };
    change(account);
    save(accounts)
}

/// Saves `accounts` and shows them. Returns false when the vault could not be written.
pub(crate) fn save(accounts: Vec<Account>) -> bool {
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
        with(|app| protect::undo_unsaved(&app.accounts));
        notice("Could not save your changes.");
    }
    saved
}

/// Adds the accounts that aren't in the vault yet, numbering names already taken.
/// Matching ignores the HOTP counter, so importing again can't rewind it.
pub(crate) fn merge(incoming: Vec<Account>) {
    let mut merged = with(|app| app.accounts.clone());
    let added = dedupe::new_accounts(&merged, incoming);
    let additions = added.len();
    merged.extend(added);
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

/// How long a clicked code stays on screen.
pub(crate) const REVEAL_SECONDS: u64 = 10;

/// Clicking a card's code or button shows the code for a few seconds and copies it,
/// unless automatic copying is off. A code already on screen is copied.
/// Counter-based accounts generate their next code first.
pub(crate) fn activate(id: &str) {
    let now = unix_now();
    let Some(account) = find_account(id) else {
        return;
    };
    if protect::needs_password(&account, protect::Then::Reveal) {
        return;
    }
    let account = protect::view(&account).into_owned();
    let (shown, auto_copy) = with(|app| (visible(app, &account, now), app.auto_copy));
    let code = match account.kind {
        Kind::Totp => account.code(now),
        Kind::Hotp if shown => match with(|app| app.counter_codes.get(id).cloned()) {
            Some(code) => code,
            None => return,
        },
        Kind::Hotp => {
            let Some(code) = next_counter_code(&account) else {
                return;
            };
            code
        }
    };
    if !shown {
        with(|app| {
            app.revealed
                .insert(account.id.clone(), now + REVEAL_SECONDS)
        });
        update_card(id);
        if !auto_copy {
            return;
        }
    }
    notice(if copy_to_clipboard(code) {
        "Code copied"
    } else {
        "Could not copy the code."
    });
}

/// Double-clicking a card copies its current code without showing it. A counter-based
/// account copies the code it last generated, and nothing if it has none yet.
pub(crate) fn copy_code(id: &str) {
    let Some(account) = find_account(id) else {
        return;
    };
    // A protected account asks for its password, then shows the code.
    if protect::needs_password(&account, protect::Then::Reveal) {
        return;
    }
    let account = protect::view(&account).into_owned();
    let code = match account.kind {
        Kind::Totp => account.code(unix_now()),
        Kind::Hotp => match with(|app| app.counter_codes.get(id).cloned()) {
            Some(code) => code,
            None => return,
        },
    };
    notice(if copy_to_clipboard(code) {
        "Code copied"
    } else {
        "Could not copy the code."
    });
}

/// Generates a counter-based account's next code, saving the new counter before the
/// code can be used.
pub(crate) fn next_counter_code(account: &Account) -> Option<String> {
    if account.counter == MAX_COUNTER {
        notice("This account has reached its counter limit.");
        return None;
    }
    let code = account.code(0);
    let previous = with(|app| app.counter_codes.insert(account.id.clone(), code.clone()));
    if change_account(&account.id, |a| {
        protect::change(a, |a| a.counter += 1);
    }) {
        return Some(code);
    }
    with(|app| match previous {
        Some(previous) => app.counter_codes.insert(account.id.clone(), previous),
        None => app.counter_codes.remove(&account.id),
    });
    None
}

/// Moves a dragged card to `to`, an index among the shown cards.
pub(crate) fn move_account(id: &str, to: usize) {
    if window().get_busy() {
        return;
    }
    let (mut accounts, shown) = with(|app| (app.accounts.clone(), app.shown.clone()));
    let order: Vec<String> = accounts.iter().map(|a| a.id.clone()).collect();
    if let Some((from, to)) = reorder::destination(&order, &shown, &id.to_owned(), to) {
        let moved = accounts.remove(from);
        accounts.insert(to, moved);
        save(accounts);
    }
}

pub(crate) fn account_action(id: &str, action: &str) {
    let mut accounts = with(|app| app.accounts.clone());
    let Some(index) = accounts.iter().position(|a| a.id == id) else {
        return;
    };
    if protect::account_action(&accounts[index], action) {
        return;
    }
    match action {
        "edit" => open_account_dialog(Some(&accounts[index])),
        "recovery" => open_recovery(&accounts[index]),
        "icon" => icons::open_picker(id),
        "always-show" => {
            change_account(id, |a| a.always_show = !a.always_show);
        }
        "secret" => {
            with(|app| app.editing = Some(id.to_owned()));
            if with(|app| app.vault.as_ref().is_some_and(Vault::is_protected)) {
                // Showing the key always asks for the password first.
                window().set_password_mode(PasswordMode::Reveal);
                open_dialog(DialogKind::Password);
            } else {
                show_secret(id);
            }
        }
        "favorite" => {
            change_account(id, |a| a.favorite = !a.favorite);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_code_digits() {
        assert_eq!(format_code("123456"), "123 456");
        assert_eq!(format_code("1234567"), "1234 567");
        assert_eq!(format_code("123456789"), "12345 6789");
        // Hidden codes are dots, which take more than one byte each.
        assert_eq!(format_code("••••••"), "••• •••");
    }
}
