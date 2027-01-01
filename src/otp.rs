//! One-time password accounts: Base32 keys, code generation and setup links.

use std::fmt;

use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};

/// A message that can be shown to the person using the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<&str> for Error {
    fn from(message: &str) -> Self {
        Self(message.to_owned())
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

pub const MAX_COUNTER: u64 = i64::MAX as u64;
/// The longest period a setup link can hold. The vault stores accounts as links, so one
/// with a longer period could be saved but never read again.
const MAX_PERIOD: u64 = i64::MAX as u64;
const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
const INVALID_KEY: &str = "Enter a valid Base32 setup key.";
const INVALID_LINK: &str = "One of the setup links is invalid.";
/// The characters of a Steam Guard code.
const STEAM_ALPHABET: &[u8; 26] = b"23456789BCDFGHJKMNPQRTVWXY";
/// Steam Guard codes are always five characters long.
pub const STEAM_DIGITS: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Totp,
    Hotp,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Totp => "totp",
            Self::Hotp => "hotp",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Algorithm {
    Sha1,
    Sha256,
    Sha512,
}

impl Algorithm {
    pub const ALL: [Self; 3] = [Self::Sha1, Self::Sha256, Self::Sha512];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sha1 => "SHA1",
            Self::Sha256 => "SHA256",
            Self::Sha512 => "SHA512",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|a| a.as_str().eq_ignore_ascii_case(value))
    }

    fn hmac(self, key: &[u8], message: &[u8]) -> Vec<u8> {
        fn run<M: Mac + KeyInit>(key: &[u8], message: &[u8]) -> Vec<u8> {
            let mut mac = <M as KeyInit>::new_from_slice(key).expect("HMAC accepts any key length");
            mac.update(message);
            mac.finalize().into_bytes().to_vec()
        }
        match self {
            Self::Sha1 => run::<Hmac<sha1::Sha1>>(key, message),
            Self::Sha256 => run::<Hmac<sha2::Sha256>>(key, message),
            Self::Sha512 => run::<Hmac<sha2::Sha512>>(key, message),
        }
    }
}

pub fn normalize_secret(value: &str) -> String {
    let mut secret: String = value
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect::<String>()
        .to_uppercase();
    while secret.ends_with('=') {
        secret.pop();
    }
    secret
}

pub fn decode_secret(value: &str) -> Result<Vec<u8>> {
    let secret = normalize_secret(value);
    let mut buffer: u32 = 0;
    let mut bits = 0;
    let mut bytes = Vec::with_capacity(secret.len() * 5 / 8);
    for c in secret.bytes() {
        let digit = ALPHABET.iter().position(|&a| a == c).ok_or(INVALID_KEY)? as u32;
        buffer = (buffer << 5) | digit;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    // Bits left over after the last whole byte are dropped, as other authenticators
    // do: services generate keys of any length, and some don't end on a byte.
    if bytes.is_empty() {
        return Err(INVALID_KEY.into());
    }
    Ok(bytes)
}

pub fn encode_secret(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let mut buffer: u32 = 0;
    let mut bits = 0;
    for &byte in bytes {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            output.push(ALPHABET[(buffer >> bits) as usize] as char);
            buffer &= (1 << bits) - 1;
        }
    }
    if bits > 0 {
        output.push(ALPHABET[(buffer << (5 - bits)) as usize] as char);
    }
    output
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).expect("the system random number generator is unavailable");
    bytes
}

pub fn new_account_id() -> String {
    base64::engine::general_purpose::URL_SAFE.encode(random_bytes::<18>())
}

/// The settings a new account is created from.
#[derive(Debug, Clone)]
pub struct Spec {
    pub name: String,
    pub issuer: String,
    pub secret: String,
    pub kind: Kind,
    pub algorithm: Algorithm,
    pub digits: u32,
    pub period: u64,
    pub counter: u64,
    /// Steam Guard: five-letter codes instead of digits. Always time-based.
    pub steam: bool,
}

impl Default for Spec {
    fn default() -> Self {
        Self {
            name: String::new(),
            issuer: String::new(),
            secret: String::new(),
            kind: Kind::Totp,
            algorithm: Algorithm::Sha1,
            digits: 6,
            period: 30,
            counter: 0,
            steam: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub issuer: String,
    pub secret: String,
    pub kind: Kind,
    pub algorithm: Algorithm,
    pub digits: u32,
    pub period: u64,
    pub counter: u64,
    /// Steam Guard: five-letter codes, with `digits` set to 5.
    pub steam: bool,
    pub favorite: bool,
    /// Backup codes from the service, for signing in without this authenticator.
    pub recovery: Vec<RecoveryCode>,
    /// Keep the code on screen instead of showing it only when clicked.
    pub always_show: bool,
    /// A picture shown in place of the initial: base64 PNG, or empty for none.
    pub icon: String,
    /// The encrypted secret of an account with its own password. `secret` and
    /// `recovery` are empty then.
    pub locked: Option<crate::protect::Sealed>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RecoveryCode {
    pub code: String,
    #[serde(default)]
    pub used: bool,
}

/// Reads recovery codes from pasted text or a file a service provided.
///
/// Codes may be one per line, or several per line separated by spaces or commas. A line
/// that is a single short code with spaces, such as `1234 5678`, stays one code. List
/// numbers and lines that read like prose are skipped.
pub fn read_recovery_codes(text: &str) -> Vec<String> {
    fn is_code(token: &str) -> bool {
        (4..=40).contains(&token.len())
            && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && token.chars().any(|c| c.is_ascii_digit())
    }
    /// A code's length and where its hyphens are, to compare the codes of one list.
    fn shape(token: &str) -> Vec<bool> {
        token.bytes().map(|b| b == b'-').collect()
    }
    // A random code can be all letters by chance. It counts when its whole line looks
    // like the list's other codes, which a line of prose doesn't.
    let separator = |c: char| c.is_whitespace() || c == ',' || c == ';';
    let shapes: Vec<Vec<bool>> = text
        .split(separator)
        .filter(|token| is_code(token))
        .map(shape)
        .collect();
    let all_codes = |line: &str| {
        line.split(separator).filter(|t| !t.is_empty()).all(|t| {
            let capitalized = t.starts_with(|c: char| c.is_ascii_uppercase())
                && t.chars().skip(1).any(|c| c.is_ascii_lowercase());
            is_code(t)
                || (!capitalized
                    && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                    && shapes.contains(&shape(t)))
        })
    };
    let mut codes: Vec<String> = Vec::new();
    let mut push = |code: String| {
        if !codes.contains(&code) {
            codes.push(code);
        }
    };
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        // Drop list markers such as "1." or "2)".
        let line = match line.split_once(['.', ')']) {
            Some((number, rest))
                if !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) =>
            {
                rest.trim()
            }
            _ => line,
        };
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // The mark this app writes after used codes when it saves them to a file.
        let line = line.strip_suffix("(used)").unwrap_or(line).trim_end();
        let joined: String = line.split_whitespace().collect();
        // Two parts of eight or more are two codes, not one written in groups.
        let grouped = line.split_whitespace().all(|part| part.len() < 8);
        if line.contains(' ') && grouped && joined.len() <= 16 && is_code(&joined) {
            push(line.split_whitespace().collect::<Vec<_>>().join(" "));
            continue;
        }
        let list = all_codes(line);
        for token in line.split(separator).filter(|t| !t.is_empty()) {
            if list || is_code(token) {
                push(token.to_owned());
            }
        }
    }
    codes
}

impl Account {
    pub fn new(spec: Spec) -> Result<Self> {
        let name = spec.name.trim();
        if name.is_empty() {
            return Err("Enter an account name.".into());
        }
        // A Steam account's codes are always five letters, whatever digits it gives.
        let digits_valid = spec.steam || (6..=9).contains(&spec.digits);
        let period_valid = (1..=MAX_PERIOD).contains(&spec.period);
        if !digits_valid || !period_valid || spec.counter > MAX_COUNTER {
            return Err("Check the digits, period and counter.".into());
        }
        if spec.steam && spec.kind != Kind::Totp {
            return Err("Steam codes are time-based.".into());
        }
        decode_secret(&spec.secret)?;
        Ok(Self {
            id: new_account_id(),
            name: name.to_owned(),
            issuer: spec.issuer.trim().to_owned(),
            secret: normalize_secret(&spec.secret),
            kind: spec.kind,
            algorithm: spec.algorithm,
            digits: if spec.steam {
                STEAM_DIGITS
            } else {
                spec.digits
            },
            period: spec.period,
            counter: spec.counter,
            steam: spec.steam,
            favorite: false,
            recovery: Vec::new(),
            always_show: false,
            icon: String::new(),
            locked: None,
        })
    }

    /// The name shown most prominently: the issuer when there is one.
    pub fn title(&self) -> &str {
        if self.issuer.is_empty() {
            &self.name
        } else {
            &self.issuer
        }
    }

    pub fn code(&self, unix_seconds: u64) -> String {
        let step = match self.kind {
            Kind::Totp => unix_seconds / self.period,
            Kind::Hotp => self.counter,
        };
        // The secret was validated when the account was created. Only a protected
        // account that isn't decrypted has none, and its code is never shown.
        let key = decode_secret(&self.secret);
        debug_assert!(
            key.is_ok(),
            "a code was asked for without the account's key"
        );
        let Ok(key) = key else {
            return "-".repeat(self.digits as usize);
        };
        let digest = self.algorithm.hmac(&key, &step.to_be_bytes());
        let offset = usize::from(digest[digest.len() - 1] & 15);
        let value =
            u32::from_be_bytes(digest[offset..offset + 4].try_into().unwrap()) & 0x7fff_ffff;
        if self.steam {
            let mut value = value as usize;
            return (0..STEAM_DIGITS)
                .map(|_| {
                    let c = STEAM_ALPHABET[value % STEAM_ALPHABET.len()] as char;
                    value /= STEAM_ALPHABET.len();
                    c
                })
                .collect();
        }
        let code = value % 10u32.pow(self.digits);
        format!("{code:0width$}", width = self.digits as usize)
    }

    /// Settings that identify the same account regardless of its counter. A Steam account
    /// also differs by `steam`.
    pub fn identity(&self) -> (&str, &str, &str, Kind, Algorithm, u32, u64) {
        (
            &self.name,
            &self.issuer,
            &self.secret,
            self.kind,
            self.algorithm,
            self.digits,
            self.period,
        )
    }

    pub fn to_uri(&self) -> String {
        let label = if self.issuer.is_empty() {
            encode_path(&self.name)
        } else {
            format!("{}:{}", encode_path(&self.issuer), encode_path(&self.name))
        };
        let mut uri = format!(
            "otpauth://{}/{label}?secret={}",
            self.kind.as_str(),
            self.secret
        );
        // An explicit issuer stops a colon in the name being read as a separator.
        if !self.issuer.is_empty() || self.name.contains(':') {
            uri.push_str("&issuer=");
            uri.push_str(&encode_query(&self.issuer));
        }
        uri.push_str(&format!(
            "&algorithm={}&digits={}",
            self.algorithm.as_str(),
            self.digits
        ));
        // The convention other authenticators read Steam accounts by.
        if self.steam {
            uri.push_str("&encoder=steam");
        }
        match self.kind {
            Kind::Totp => uri.push_str(&format!("&period={}", self.period)),
            Kind::Hotp => uri.push_str(&format!("&counter={}", self.counter)),
        }
        uri
    }

    pub fn from_uri(text: &str) -> Result<Self> {
        let uri = Uri::parse(text)?;
        // Some apps write Steam accounts as otpauth://steam links.
        if uri.scheme != "otpauth" || !matches!(uri.host.as_str(), "totp" | "hotp" | "steam") {
            return Err("Use an otpauth://totp or otpauth://hotp setup link.".into());
        }
        let [label] = uri.path.as_slice() else {
            return Err("Use an otpauth://totp or otpauth://hotp setup link.".into());
        };
        let (issuer, name) = match uri.query("issuer") {
            None => match label.split_once(':') {
                Some((issuer, name)) => (issuer.to_owned(), name.to_owned()),
                None => (String::new(), label.clone()),
            },
            Some(issuer) => (
                issuer.to_owned(),
                strip_issuer(label, issuer)
                    .unwrap_or(label.as_str())
                    .to_owned(),
            ),
        };
        let number = |key: &str, fallback: u64| -> Result<u64> {
            match uri.query(key) {
                None => Ok(fallback),
                Some(value) => value
                    .parse::<i64>()
                    .ok()
                    .and_then(|n| u64::try_from(n).ok())
                    .ok_or_else(|| {
                        if value.parse::<i64>().is_ok() {
                            Error::from("Check the digits, period and counter.")
                        } else {
                            Error::from("The setup link contains an invalid number.")
                        }
                    }),
            }
        };
        let algorithm = match uri.query("algorithm") {
            None => Algorithm::Sha1,
            Some(value) => {
                Algorithm::parse(value).ok_or("The setup link uses an unsupported algorithm.")?
            }
        };
        let kind = if uri.host == "hotp" {
            Kind::Hotp
        } else {
            Kind::Totp
        };
        let encoder = uri.query("encoder").unwrap_or_default();
        let steam = uri.host == "steam" || encoder.eq_ignore_ascii_case("steam");
        if kind == Kind::Hotp && uri.query("counter").is_none() {
            return Err("The HOTP setup link is missing its counter.".into());
        }
        let digits = number("digits", 6)?;
        Self::new(Spec {
            // A label of only "Issuer:" names the account after its issuer.
            name: if name.trim().is_empty() {
                issuer.clone()
            } else {
                name
            },
            issuer,
            secret: uri.query("secret").unwrap_or_default().to_owned(),
            kind,
            algorithm,
            digits: u32::try_from(digits).unwrap_or(0),
            period: number("period", 30)?,
            counter: number("counter", 0)?,
            steam,
        })
    }
}

/// The rest of `label` after `issuer` and a colon, such as "alex" from "GitHub:alex".
/// Letter case is ignored, so "github:alex" with the issuer "GitHub" is "alex" too.
pub(crate) fn strip_issuer<'a>(label: &'a str, issuer: &str) -> Option<&'a str> {
    if issuer.is_empty() {
        return None;
    }
    let rest = label.get(issuer.len()..)?.strip_prefix(':')?;
    (label[..issuer.len()].to_lowercase() == issuer.to_lowercase()).then_some(rest)
}

/// The parts of a URI that setup links use.
pub(crate) struct Uri {
    pub scheme: String,
    pub host: String,
    pub path: Vec<String>,
    pub query: Vec<(String, String)>,
}

impl Uri {
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.split('#').next().unwrap_or_default();
        let (scheme, rest) = text.split_once(':').ok_or(INVALID_LINK)?;
        if scheme.is_empty()
            || !scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            || !scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        {
            return Err(INVALID_LINK.into());
        }
        let rest = rest.strip_prefix("//").ok_or(INVALID_LINK)?;
        let (before_query, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (host, path) = match before_query.find('/') {
            Some(index) => (&before_query[..index], &before_query[index + 1..]),
            None => (before_query, ""),
        };
        let path = if before_query.contains('/') {
            path.split('/')
                .map(|segment| decode(segment, false))
                .collect::<Result<_>>()?
        } else {
            Vec::new()
        };
        let query = query
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                Ok((decode(key, true)?, decode(value, true)?))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            scheme: scheme.to_ascii_lowercase(),
            host: decode(host, false)?.to_lowercase(),
            path,
            query,
        })
    }

    /// The last value given for `key`, as query strings are usually read.
    pub fn query(&self, key: &str) -> Option<&str> {
        self.query
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

fn decode(text: &str, plus_is_space: bool) -> Result<String> {
    let bytes = text.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = bytes.get(i + 1..i + 3).ok_or(INVALID_LINK)?;
                let hex = std::str::from_utf8(hex).map_err(|_| INVALID_LINK)?;
                output.push(u8::from_str_radix(hex, 16).map_err(|_| INVALID_LINK)?);
                i += 3;
            }
            b'+' if plus_is_space => {
                output.push(b' ');
                i += 1;
            }
            byte => {
                output.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8(output).map_err(|_| INVALID_LINK.into())
}

fn encode(text: &str, keep: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric()
            || b"-._~".contains(&byte)
            || keep.as_bytes().contains(&byte)
        {
            output.push(byte as char);
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}

/// Encodes one part of a label. A colon is escaped, since it separates issuer and name.
fn encode_path(text: &str) -> String {
    encode(text, "!$&'()*+,;=@")
}

fn encode_query(text: &str) -> String {
    encode(text, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(
        secret: &str,
        kind: Kind,
        algorithm: Algorithm,
        digits: u32,
        counter: u64,
    ) -> Account {
        Account::new(Spec {
            name: "test".into(),
            secret: secret.into(),
            kind,
            algorithm,
            digits,
            counter,
            ..Spec::default()
        })
        .unwrap()
    }

    #[test]
    fn matches_rfc_4226_counter_vectors() {
        let secret = encode_secret(b"12345678901234567890");
        let expected = [
            "755224", "287082", "359152", "969429", "338314", "254676", "287922", "162583",
            "399871", "520489",
        ];
        for (counter, code) in expected.iter().enumerate() {
            let a = account(&secret, Kind::Hotp, Algorithm::Sha1, 6, counter as u64);
            assert_eq!(a.code(0), *code);
        }
    }

    #[test]
    fn matches_rfc_6238_vectors_for_all_algorithms() {
        let cases = [
            (Algorithm::Sha1, &b"12345678901234567890"[..], "94287082"),
            (
                Algorithm::Sha256,
                b"12345678901234567890123456789012",
                "46119246",
            ),
            (
                Algorithm::Sha512,
                b"1234567890123456789012345678901234567890123456789012345678901234",
                "90693936",
            ),
        ];
        for (algorithm, key, code) in cases {
            let a = account(&encode_secret(key), Kind::Totp, algorithm, 8, 0);
            assert_eq!(a.code(59), code);
        }
    }

    #[test]
    fn round_trips_base32() {
        for bytes in [&b"f"[..], b"fo", b"foo", b"foob", b"fooba", b"foobar"] {
            assert_eq!(decode_secret(&encode_secret(bytes)).unwrap(), bytes);
        }
        assert_eq!(normalize_secret("jbsw y3dp-ehpk==="), "JBSWY3DPEHPK");
        assert!(decode_secret("JBSWY3DP1").is_err());
        assert!(decode_secret("").is_err());
        assert!(decode_secret("B").is_err());
    }

    #[test]
    fn drops_bits_left_after_the_last_byte() {
        // 20 characters are 100 bits: 12 bytes, and four bits that are 0001 here.
        let key = decode_secret("JBSWY3DPEHPK3PXPJBSB").unwrap();
        assert_eq!(key.len(), 12);
        assert_eq!(key, decode_secret("JBSWY3DPEHPK3PXPJBSA").unwrap());
        assert!(Account::from_uri("otpauth://totp/a?secret=JBSWY3DPEHPK3PXPJBSB").is_ok());
    }

    #[test]
    fn makes_steam_codes() {
        let link = "otpauth://totp/Steam:alex?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Steam&encoder=steam";
        let a = Account::from_uri(link).unwrap();
        assert!(a.steam);
        assert_eq!((a.kind, a.digits, a.period), (Kind::Totp, 5, 30));
        // HMAC-SHA1 of RFC 6238's key at 59 seconds, in Steam's letters.
        assert_eq!(a.code(59), "PV9M4");
        for time in [0, 1_111_111_109, 1_700_000_000, 2_000_000_000] {
            let code = a.code(time);
            assert_eq!(code.len(), 5);
            assert!(code.bytes().all(|c| STEAM_ALPHABET.contains(&c)), "{code}");
            assert_eq!(code, a.code(time));
        }

        let exported = a.to_uri();
        assert!(exported.contains("&encoder=steam"), "{exported}");
        let restored = Account::from_uri(&exported).unwrap();
        assert_eq!(restored.identity(), a.identity());
        assert!(restored.steam);

        let other = Account::from_uri(
            "otpauth://steam/Steam:alex?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&digits=5",
        )
        .unwrap();
        assert!(other.steam);
        assert_eq!(other.code(59), "PV9M4");
        // Ordinary accounts are unchanged.
        let plain = Account::from_uri("otpauth://totp/a?secret=JBSWY3DP").unwrap();
        assert!(!plain.steam && !plain.to_uri().contains("encoder"));
    }

    #[test]
    fn names_accounts_after_their_issuer_when_the_label_has_no_name() {
        for link in [
            "otpauth://totp/GitHub:?secret=JBSWY3DP&issuer=GitHub",
            "otpauth://totp/?secret=JBSWY3DP&issuer=GitHub",
            "otpauth://totp/GitHub:%20?secret=JBSWY3DP",
        ] {
            let a = Account::from_uri(link).unwrap();
            assert_eq!((a.issuer.as_str(), a.name.as_str()), ("GitHub", "GitHub"));
        }
        // The issuer is taken off the label whatever its letter case.
        let link = "otpauth://totp/github:alex?secret=JBSWY3DP&issuer=GitHub";
        let b = Account::from_uri(link).unwrap();
        assert_eq!((b.issuer.as_str(), b.name.as_str()), ("GitHub", "alex"));
        assert_eq!(strip_issuer("GITHUB:alex", "GitHub"), Some("alex"));
        assert_eq!(strip_issuer("GitLab:alex", "GitHub"), None);
        assert_eq!(strip_issuer("Git", "GitHub"), None);
        assert_eq!(strip_issuer("alex", ""), None);
    }

    #[test]
    fn reads_stored_setup_links() {
        let a = Account::from_uri(
            "otpauth://totp/Example%20Co:alice@example.com?secret=JBSWY3DPEHPK3PXP&issuer=Example+Co&algorithm=SHA1&digits=6&period=30",
        )
        .unwrap();
        assert_eq!(
            (a.issuer.as_str(), a.name.as_str()),
            ("Example Co", "alice@example.com")
        );
        assert_eq!(a.code(1_700_000_000), "324550");

        let b = Account::from_uri(
            "otpauth://hotp/Counter:%20key?secret=GEZDGNBVGY3TQOJQ&issuer&algorithm=SHA1&digits=6&counter=7",
        )
        .unwrap();
        assert_eq!((b.issuer.as_str(), b.name.as_str()), ("", "Counter: key"));
        assert_eq!((b.kind, b.counter), (Kind::Hotp, 7));
        assert_eq!(b.code(0), "632007");

        let c = Account::from_uri(
            "otpauth://totp/Big%20Bank:%C3%9Cn%C3%AFcode%20&%20more?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Big+Bank&algorithm=SHA512&digits=8&period=60",
        )
        .unwrap();
        assert_eq!(c.name, "Ünïcode & more");
        assert_eq!(
            (c.algorithm, c.digits, c.period),
            (Algorithm::Sha512, 8, 60)
        );
        assert_eq!(c.code(1_700_000_000), "22560896");
    }

    #[test]
    fn preserves_labels_and_settings_through_export() {
        let mut cases = vec![
            Account::new(Spec {
                name: "a:b / c?d&e=f#g%h+i".into(),
                issuer: "Iss:uer & Co".into(),
                secret: "JBSWY3DP".into(),
                algorithm: Algorithm::Sha256,
                digits: 7,
                period: 45,
                ..Spec::default()
            })
            .unwrap(),
            Account::new(Spec {
                name: "no: issuer".into(),
                secret: "JBSWY3DP".into(),
                kind: Kind::Hotp,
                counter: 42,
                ..Spec::default()
            })
            .unwrap(),
        ];
        for original in cases.drain(..) {
            let restored = Account::from_uri(&original.to_uri()).unwrap();
            assert_eq!(restored.identity(), original.identity());
            assert_eq!(restored.counter, original.counter);
        }
    }

    #[test]
    fn only_accepts_settings_that_can_be_read_back() {
        let spec = |period, counter| Spec {
            name: "alex".into(),
            secret: "JBSWY3DP".into(),
            period,
            counter,
            ..Spec::default()
        };
        let longest = Account::new(spec(MAX_PERIOD, MAX_COUNTER)).unwrap();
        assert_eq!(
            Account::from_uri(&longest.to_uri()).unwrap().period,
            MAX_PERIOD
        );
        assert!(Account::new(spec(MAX_PERIOD + 1, 0)).is_err());
        assert!(Account::new(spec(30, MAX_COUNTER + 1)).is_err());
    }

    #[test]
    fn keeps_recovery_codes_without_digits() {
        // About one in ten random codes of this kind has no digit.
        let text = "Your recovery codes:\n9f3k2l8m\nqwhzkdpv\n2b7x4q1z  mnbvcxzl\n";
        assert_eq!(
            read_recovery_codes(text),
            ["9f3k2l8m", "qwhzkdpv", "2b7x4q1z", "mnbvcxzl"]
        );
        assert_eq!(
            read_recovery_codes("abcd-efgh\n1bcd-2fgh\n"),
            ["abcd-efgh", "1bcd-2fgh"]
        );
        // So does a used one in a file the app saved.
        assert_eq!(
            read_recovery_codes("# GitHub\n\nqwhzkdpv  (used)\n9f3k2l8m\n"),
            ["qwhzkdpv", "9f3k2l8m"]
        );
        // Words are not codes, even when they are as long as one.
        let prose = "Recovery\nbackup codes\nKeep these somewhere safe\n9f3k2l8m\n";
        assert_eq!(read_recovery_codes(prose), ["9f3k2l8m"]);
    }

    #[test]
    fn reads_recovery_codes_in_common_formats() {
        let github = "\u{feff}a1b2c-3d4e5\nf6a7b-8c9d0\n\na1b2c-3d4e5\n";
        assert_eq!(read_recovery_codes(github), ["a1b2c-3d4e5", "f6a7b-8c9d0"]);
        let google = "BACKUP VERIFICATION CODES\n1. 1234 5678\n2. 2345 6789\nKeep these codes somewhere safe.";
        assert_eq!(read_recovery_codes(google), ["1234 5678", "2345 6789"]);
        let inline = "Your codes: 9f3k2l8m, 2b7x4q1z; 7h6g5f4d";
        assert_eq!(
            read_recovery_codes(inline),
            ["9f3k2l8m", "2b7x4q1z", "7h6g5f4d"]
        );
        assert!(read_recovery_codes("no codes here at all").is_empty());
    }

    #[test]
    fn rejects_malformed_setup_data() {
        for link in [
            "https://example.com",
            "otpauth://totp?secret=JBSWY3DP",
            "otpauth://totp/a/b?secret=JBSWY3DP",
            "otpauth://totp/a?secret=JBSWY3DP&digits=x",
            "otpauth://totp/a?secret=JBSWY3DP&digits=5",
            "otpauth://totp/a?secret=JBSWY3DP&period=0",
            "otpauth://totp/a?secret=JBSWY3DP&algorithm=MD5",
            "otpauth://hotp/a?secret=JBSWY3DP",
            "otpauth://totp/a?secret=JBSWY3D1",
            "otpauth://totp/%ZZ?secret=JBSWY3DP",
            "otpauth://totp/?secret=JBSWY3DP",
        ] {
            assert!(Account::from_uri(link).is_err(), "{link}");
        }
    }
}
