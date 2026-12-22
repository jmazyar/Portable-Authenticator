//! Decides which imported accounts are new, and keeps their names apart from the
//! accounts already in the vault.

use crate::otp::{Account, decode_secret};

/// Whether `name` is `base` itself or `base` with a number added, such as `base (2)`.
fn is_numbered(name: &str, base: &str) -> bool {
    if name == base {
        return true;
    }
    name.strip_prefix(base)
        .and_then(|rest| rest.strip_prefix(" ("))
        .and_then(|rest| rest.strip_suffix(')'))
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// Whether `incoming` is `existing`. The HOTP counter is ignored, so importing again
/// can't rewind it. An account with the same key and settings is the same account
/// whatever it is called, so a key written in another case or with spaces matches too.
/// A protected account has no readable key, so it matches only the same encrypted copy,
/// possibly imported earlier under a numbered name: two different protected accounts with
/// the same name and settings are both kept.
fn same_account(existing: &Account, incoming: &Account) -> bool {
    if existing.locked != incoming.locked || existing.steam != incoming.steam {
        return false;
    }
    let (_, issuer, secret, kind, algorithm, digits, period) = existing.identity();
    let (_, issuer2, secret2, kind2, algorithm2, digits2, period2) = incoming.identity();
    if (kind, algorithm, digits, period) != (kind2, algorithm2, digits2, period2) {
        return false;
    }
    if existing.locked.is_none() {
        return match (decode_secret(secret), decode_secret(secret2)) {
            (Ok(key), Ok(key2)) => key == key2,
            _ => secret == secret2,
        };
    }
    issuer == issuer2 && secret == secret2 && is_numbered(&existing.name, &incoming.name)
}

fn same_label(a: &Account, issuer: &str, name: &str) -> bool {
    a.issuer.to_lowercase() == issuer.to_lowercase() && a.name.to_lowercase() == name.to_lowercase()
}

/// Returns the incoming accounts that aren't in `existing` yet, in order. An account
/// whose issuer and name are already taken gets " (2)", " (3)" and so on added to its name.
pub fn new_accounts(existing: &[Account], incoming: Vec<Account>) -> Vec<Account> {
    let mut added: Vec<Account> = Vec::new();
    for mut account in incoming {
        if existing
            .iter()
            .chain(&added)
            .any(|a| same_account(a, &account))
        {
            continue;
        }
        let taken = |name: &str| {
            existing
                .iter()
                .chain(&added)
                .any(|a| same_label(a, &account.issuer, name))
        };
        if taken(&account.name) {
            let name = (2..)
                .map(|n| format!("{} ({n})", account.name))
                .find(|name| !taken(name))
                .expect("a free number");
            account.name = name;
        }
        added.push(account);
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::otp::Spec;

    fn account(issuer: &str, name: &str, secret: &str) -> Account {
        Account::new(Spec {
            name: name.into(),
            issuer: issuer.into(),
            secret: secret.into(),
            ..Spec::default()
        })
        .unwrap()
    }

    fn names(accounts: &[Account]) -> Vec<&str> {
        accounts.iter().map(|a| a.name.as_str()).collect()
    }

    #[test]
    fn numbers_taken_names() {
        let existing = vec![account("GitHub", "alex", "JBSWY3DPEHPK3PXP")];
        let added = new_accounts(
            &existing,
            vec![
                account("GitHub", "alex", "GEZDGNBVGY3TQOJQ"),
                account("GitHub", "Alex", "MFRGGZDFMZTWQ2LK"),
                account("GitLab", "alex", "NBSWY3DPO5XXE3DE"),
            ],
        );
        assert_eq!(names(&added), ["alex (2)", "Alex (3)", "alex"]);
    }

    #[test]
    fn skips_accounts_already_in_the_vault() {
        let existing = vec![account("GitHub", "alex", "JBSWY3DPEHPK3PXP")];
        let mut again = account("GitHub", "alex", "JBSWY3DPEHPK3PXP");
        again.counter = 5;
        assert!(new_accounts(&existing, vec![again]).is_empty());
        // The same account twice in one import is added once.
        let twice = vec![
            account("Bank", "me", "GEZDGNBVGY3TQOJQ"),
            account("Bank", "me", "GEZDGNBVGY3TQOJQ"),
        ];
        assert_eq!(names(&new_accounts(&existing, twice)), ["me"]);
    }

    #[test]
    fn recognizes_numbered_copies_on_a_second_import() {
        let existing = vec![account("GitHub", "alex", "JBSWY3DPEHPK3PXP")];
        let other = account("GitHub", "alex", "GEZDGNBVGY3TQOJQ");
        let added = new_accounts(&existing, vec![other.clone()]);
        assert_eq!(names(&added), ["alex (2)"]);
        let vault: Vec<Account> = existing.into_iter().chain(added).collect();
        assert!(new_accounts(&vault, vec![other]).is_empty());
    }

    #[test]
    fn skips_the_same_key_under_another_name() {
        let existing = vec![account("GitHub", "alex", "JBSWY3DPEHPK3PXP")];
        let again = vec![
            account("github", "Alex Smith", "jbsw y3dp ehpk 3pxp"),
            account("", "alex@example.com", "JBSWY3DPEHPK3PXP===="),
        ];
        assert!(new_accounts(&existing, again).is_empty());
        // The same key with other settings is another account.
        let mut longer = account("GitHub", "alex", "JBSWY3DPEHPK3PXP");
        longer.digits = 8;
        assert_eq!(names(&new_accounts(&existing, vec![longer])), ["alex (2)"]);
    }

    #[test]
    fn reads_numbered_names() {
        assert!(is_numbered("alex", "alex"));
        assert!(is_numbered("alex (12)", "alex"));
        assert!(!is_numbered("alex ()", "alex"));
        assert!(!is_numbered("alex (x)", "alex"));
        assert!(!is_numbered("alexa", "alex"));
    }

    #[test]
    fn keeps_different_protected_accounts() {
        let first =
            crate::protect::protect(&account("Bank", "me", "JBSWY3DPEHPK3PXP"), "password1");
        let other =
            crate::protect::protect(&account("Bank", "me", "GEZDGNBVGY3TQOJQ"), "password1");
        // A different protected account with the same label is kept, under a new name.
        let added = new_accounts(std::slice::from_ref(&first), vec![other, first.clone()]);
        assert_eq!(names(&added), ["me (2)"]);
    }
}
