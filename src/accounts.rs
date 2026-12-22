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

/// How a code is shown on its card. Steam codes are letters and stay in one piece.
pub(crate) fn show_code(account: &Account, code: &str) -> SharedString {
    if account.steam {
        return code.into();
    }
    format_code(code)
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

/// How many seconds before a time-based code expires the next one is shown.
const NEXT_SECONDS: i32 = 5;

/// The code after the current one, shown small during a shown code's last seconds so an
/// expiring code isn't used. Empty at other times.
fn next_code(account: &Account, shown: bool, now: u64) -> SharedString {
    if account.kind != Kind::Totp || !shown || remaining(account, now) > NEXT_SECONDS {
        return SharedString::new();
    }
    show_code(account, &account.code(now + account.period))
}

/// The code on a card, as `row` shows it.
fn card_code(app: &App, account: &Account, shown: bool, now: u64) -> SharedString {
    match account.kind {
        Kind::Totp if shown => show_code(account, &account.code(now)),
        // Dots in place of a hidden code keep the card's layout.
        Kind::Totp => show_code(account, &"•".repeat(account.digits as usize)),
        Kind::Hotp if shown => app
            .counter_codes
            .get(&account.id)
            .map(|c| show_code(account, c))
            .unwrap_or_default(),
        Kind::Hotp => SharedString::new(),
    }
}

/// The card of `account`, the card at `index` of the `total` shown.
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
    let code = card_code(app, account, shown, now);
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
        next: next_code(account, shown, now),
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

/// Whether an account matches every word of a search, in its name or its issuer, so
/// "github alex" finds alex's GitHub account. `words` are lowercase.
fn matches_search(account: &Account, words: &[&str]) -> bool {
    let name = account.name.to_lowercase();
    let issuer = account.issuer.to_lowercase();
    words
        .iter()
        .all(|word| name.contains(word) || issuer.contains(word))
}

/// Rebuilds the visible rows after the accounts, page or search change.
pub(crate) fn refresh() {
    let ui = window();
    let favorites = ui.get_page() == Page::Favorites;
    let query = ui.get_query().to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    with(|app| {
        let now = unix_now();
        app.now = now;
        let accounts: Vec<&Account> = app
            .accounts
            .iter()
            .filter(|a| (!favorites || a.favorite) && matches_search(a, &words))
            .collect();
        let total = accounts.len();
        let mut rows = Vec::with_capacity(total);
        for (index, account) in accounts.iter().enumerate() {
            rows.push(row(app, account, index, total, now));
        }
        let shown: Vec<String> = accounts.iter().map(|a| a.id.clone()).collect();
        app.shown = shown;
        app.rows.set_vec(rows);
        // Forget the pictures of accounts that were removed.
        icons::retain(|id| app.accounts.iter().any(|a| a.id == id));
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
        if let Some(account) = app.accounts.iter().find(|a| a.id == id) {
            let data = row(app, account, index, app.shown.len(), now);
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
        let total = app.shown.len();
        for (index, id) in app.shown.iter().enumerate() {
            let Some(mut current) = app.rows.row_data(index) else {
                continue;
            };
            // A hidden code has nothing to count down. A protected account's card can still
            // change, when its decrypted copy is dropped.
            if !current.visible && !current.locked && !app.revealed.contains_key(id) {
                continue;
            }
            let Some(account) = app.accounts.iter().find(|a| &a.id == id) else {
                continue;
            };
            let shown = visible(app, account, now);
            if current.locked || shown != current.visible {
                // A code shown or hidden changes more of the card than its code.
                let data = row(app, account, index, total, now);
                if current != data {
                    app.rows.set_row_data(index, data);
                }
                continue;
            }
            // Otherwise only the code, its countdown and the next code move on.
            let code = card_code(app, account, shown, now);
            let left = remaining(account, now);
            let next = next_code(account, shown, now);
            if current.code != code || current.remaining != left || current.next != next {
                current.code = code;
                current.remaining = left;
                current.next = next;
                app.rows.set_row_data(index, current);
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
/// Accounts an import skipped, such as damaged or unsupported records, are counted in
/// the message.
pub(crate) fn merge(incoming: impl Into<imports::Imported>) {
    let imports::Imported { accounts, skipped } = incoming.into();
    let mut merged = with(|app| app.accounts.clone());
    let added = dedupe::new_accounts(&merged, accounts);
    let additions = added.len();
    merged.extend(added);
    let message = match additions {
        0 => "These accounts are already in your vault".to_owned(),
        1 => "Account added".to_owned(),
        n => format!("{n} accounts added"),
    };
    let message = match skipped {
        0 if additions == 0 => format!("{message}."),
        0 => message,
        1 => format!("{message}. 1 account could not be read and was skipped."),
        n => format!("{message}. {n} accounts could not be read and were skipped."),
    };
    if additions == 0 || save(merged) {
        notice(&message);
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
    let accounts = with(|app| app.accounts.clone());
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
        // Moves among the cards on screen, so a card on Favorites or in search results
        // passes the next one shown, not an account that is hidden.
        "up" | "down" => {
            let position = with(|app| app.shown.iter().position(|s| s == id));
            match (action, position) {
                ("up", Some(position)) if position > 0 => move_account(id, position - 1),
                ("down", Some(position)) => move_account(id, position + 1),
                _ => {}
            }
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
    use crate::otp::{Account, Spec};

    #[test]
    fn groups_code_digits() {
        assert_eq!(format_code("123456"), "123 456");
        assert_eq!(format_code("1234567"), "1234 567");
        assert_eq!(format_code("123456789"), "12345 6789");
        // Hidden codes are dots, which take more than one byte each.
        assert_eq!(format_code("••••••"), "••• •••");
    }

    #[test]
    fn matches_each_search_word() {
        let account = Account::new(Spec {
            name: "Alex".into(),
            issuer: "GitHub".into(),
            secret: "JBSWY3DP".into(),
            ..Spec::default()
        })
        .unwrap();
        for query in ["", "git", "github alex", "ALEX  hub", "alex github"] {
            let query = query.to_lowercase();
            let words: Vec<&str> = query.split_whitespace().collect();
            assert!(matches_search(&account, &words), "{query}");
        }
        for query in ["gitlab", "github sam", "alexa"] {
            assert!(!matches_search(&account, &[query]), "{query}");
        }
    }

    #[test]
    fn shows_the_next_code_near_the_end_of_a_period() {
        let mut account = Account::new(Spec {
            name: "alex".into(),
            secret: "JBSWY3DP".into(),
            ..Spec::default()
        })
        .unwrap();
        // 1_699_999_980 starts a 30-second period.
        let start = 1_699_999_980;
        assert_eq!(next_code(&account, true, start), "");
        assert_eq!(next_code(&account, true, start + 24), "");
        let next = show_code(&account, &account.code(start + 30));
        assert_eq!(next_code(&account, true, start + 25), next);
        assert_eq!(next_code(&account, true, start + 29), next);
        assert_eq!(next_code(&account, false, start + 29), "");
        account.steam = true;
        let steam = account.code(start + 30);
        assert_eq!(next_code(&account, true, start + 29), steam.as_str());
        account.steam = false;
        account.kind = Kind::Hotp;
        assert_eq!(next_code(&account, true, start + 29), "");
    }

    #[test]
    fn shows_steam_codes_in_one_piece() {
        let mut account = Account::new(Spec {
            name: "alex".into(),
            secret: "JBSWY3DP".into(),
            steam: true,
            ..Spec::default()
        })
        .unwrap();
        assert_eq!(show_code(&account, "PV9M4"), "PV9M4");
        account.steam = false;
        assert_eq!(show_code(&account, "123456"), "123 456");
    }
}
