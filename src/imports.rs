//! Reading accounts from setup links, Google Authenticator transfers, QR images, and the
//! plain exports of Aegis, 2FAS and andOTP.

use base64::Engine;
use serde_json::Value as Json;

use crate::otp::{
    Account, Algorithm, Error, Kind, MAX_COUNTER, Result, Spec, Uri, encode_secret, strip_issuer,
};

const INVALID_EXPORT: &str = "Invalid Google Authenticator export.";
const NO_ACCOUNTS: &str = "No accounts were found.";
const NONE_READABLE: &str =
    "None of the accounts could be read. They may be damaged or of an unsupported type.";
const UNKNOWN_FILE: &str = "This file is not a supported export.";
const AEGIS_ENCRYPTED: &str = "Export the Aegis vault without encryption, then import it.";
const TWO_FAS_ENCRYPTED: &str = "Export the 2FAS backup without a password, then import it.";

const NOT_FOUND: &str = "No readable QR code was found in the image.";

/// Reads the text of a QR code in an image file.
pub fn read_qr_image(bytes: &[u8]) -> Result<String> {
    read_qr(image::load_from_memory(bytes).map_err(|_| NOT_FOUND)?)
}

/// Finds and decodes a QR code anywhere in `image`.
pub fn read_qr(image: image::DynamicImage) -> Result<String> {
    // Large photos decode slowly, and most codes survive downscaling. A small code on a
    // large screen doesn't, so the full size is tried when nothing was found.
    let small = (image.width().max(image.height()) > 1600).then(|| image.thumbnail(1600, 1600));
    small
        .as_ref()
        .and_then(decode_qr)
        .or_else(|| decode_qr(&image))
        .ok_or_else(|| NOT_FOUND.into())
}

/// The text of the first readable QR code in `image`, at its own size.
fn decode_qr(image: &image::DynamicImage) -> Option<String> {
    let mut prepared = rqrr::PreparedImage::prepare(image.to_luma8());
    prepared
        .detect_grids()
        .into_iter()
        .find_map(|grid| grid.decode().ok().map(|(_, text)| text))
}

/// The accounts an import found, and how many of its records could not be used.
#[derive(Debug, Default)]
pub struct Imported {
    pub accounts: Vec<Account>,
    /// Damaged records, and accounts of a type this app doesn't support.
    pub skipped: usize,
}

impl From<Vec<Account>> for Imported {
    fn from(accounts: Vec<Account>) -> Self {
        Self {
            accounts,
            skipped: 0,
        }
    }
}

impl Imported {
    /// Fails when nothing could be read, saying whether records were skipped.
    fn found(self) -> Result<Self> {
        match (self.accounts.is_empty(), self.skipped) {
            (false, _) => Ok(self),
            (true, 0) => Err(NO_ACCOUNTS.into()),
            (true, _) => Err(NONE_READABLE.into()),
        }
    }
}

/// Reads one setup link per line. Blank lines and lines starting with `#` are skipped.
/// A Google Authenticator transfer skips the records it can't read. The JSON exports of
/// Aegis, 2FAS and andOTP are read too.
pub fn read_setup_links(text: &str) -> Result<Imported> {
    let trimmed = text.trim().trim_start_matches('\u{feff}');
    if trimmed.starts_with(['{', '[']) {
        return read_json_export(trimmed);
    }
    let mut import = Imported::default();
    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        const MIGRATION: &str = "otpauth-migration:";
        if line
            .get(..MIGRATION.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(MIGRATION))
        {
            let uri = Uri::parse(line)?;
            if uri.scheme == "otpauth-migration" && uri.host == "offline" {
                let transfer = google_export(&uri)?;
                import.accounts.extend(transfer.accounts);
                import.skipped += transfer.skipped;
                continue;
            }
        }
        import.accounts.push(Account::from_uri(line)?);
    }
    import.found()
}

fn google_export(uri: &Uri) -> Result<Imported> {
    let data = uri
        .query("data")
        .ok_or("This export has no account data.")?
        .replace([' ', '-'], "+")
        .replace('_', "/");
    let engine = base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new()
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
    );
    let payload = engine.decode(data).map_err(|_| INVALID_EXPORT)?;
    let payload = Proto::parse(&payload)?;
    if payload.last_int(2).unwrap_or(1) != 1 {
        return Err("Unsupported Google Authenticator export version.".into());
    }
    let mut import = Imported::default();
    for record in payload.all(1) {
        // One damaged or unsupported account doesn't stop the others.
        match google_account(record) {
            Ok(account) => import.accounts.push(account),
            Err(_) => import.skipped += 1,
        }
    }
    Ok(import)
}

/// Reads one account of a Google Authenticator transfer.
fn google_account(record: &Value<'_>) -> Result<Account> {
    let Value::Bytes(record) = record else {
        return Err(INVALID_EXPORT.into());
    };
    let fields = Proto::parse(record)?;
    let text = |index| -> Result<String> {
        String::from_utf8(fields.last_bytes(index)?.to_vec()).map_err(|_| INVALID_EXPORT.into())
    };
    let issuer = text(3)?;
    let label = text(2)?;
    let algorithm = match fields.last_int(4) {
        None | Some(0 | 1) => Algorithm::Sha1,
        Some(2) => Algorithm::Sha256,
        Some(3) => Algorithm::Sha512,
        _ => return Err("Unsupported algorithm in Google Authenticator export.".into()),
    };
    let digits = match fields.last_int(5) {
        None | Some(0 | 1) => 6,
        Some(2) => 8,
        _ => return Err("Unsupported digit count in Google Authenticator export.".into()),
    };
    let kind = match fields.last_int(6) {
        Some(1) => Kind::Hotp,
        Some(2) => Kind::Totp,
        _ => return Err("Unsupported account type in Google Authenticator export.".into()),
    };
    let name = match strip_issuer(&label, &issuer) {
        Some(rest) => rest.to_owned(),
        None => label,
    };
    let counter = match fields.last(7) {
        None => 0,
        Some(Value::Int(n)) if *n <= MAX_COUNTER => *n,
        _ => return Err("Invalid counter in Google Authenticator export.".into()),
    };
    Account::new(Spec {
        name: if name.is_empty() {
            issuer.clone()
        } else {
            name
        },
        issuer,
        secret: encode_secret(fields.last_bytes(1)?),
        kind,
        algorithm,
        digits,
        counter,
        ..Spec::default()
    })
}

/// Reads the plain JSON export of Aegis, 2FAS or andOTP, told apart by their shape.
fn read_json_export(text: &str) -> Result<Imported> {
    let json: Json = serde_json::from_str(text).map_err(|_| UNKNOWN_FILE)?;
    let import = if json.get("db").is_some() {
        aegis(&json)?
    } else if json.get("services").is_some() || json.get("servicesEncrypted").is_some() {
        two_fas(&json)?
    } else if let Some(entries) = json.as_array() {
        and_otp(entries)
    } else {
        return Err(UNKNOWN_FILE.into());
    };
    import.found()
}

/// An Aegis export: `{"header": {"slots": null}, "db": {"entries": [...]}}`. An encrypted
/// one has key slots, and its `db` is encrypted text.
fn aegis(json: &Json) -> Result<Imported> {
    let slots = json.get("header").and_then(|header| header.get("slots"));
    if slots.is_some_and(|slots| !slots.is_null()) || json["db"].is_string() {
        return Err(AEGIS_ENCRYPTED.into());
    }
    let entries = json["db"]["entries"].as_array().ok_or(UNKNOWN_FILE)?;
    Ok(collect(entries.iter().map(|entry| {
        let info = &entry["info"];
        Record {
            kind: text(entry, "type"),
            issuer: text(entry, "issuer"),
            name: text(entry, "name"),
            secret: text(info, "secret"),
            algorithm: text(info, "algo"),
            digits: number(info, "digits"),
            period: number(info, "period"),
            counter: number(info, "counter"),
        }
    })))
}

/// A 2FAS backup: `{"services": [{"name", "secret", "otp": {...}}]}`. One saved with a
/// password has its services in `servicesEncrypted` instead.
fn two_fas(json: &Json) -> Result<Imported> {
    if !json["servicesEncrypted"].is_null() {
        return Err(TWO_FAS_ENCRYPTED.into());
    }
    let services = json["services"].as_array().ok_or(UNKNOWN_FILE)?;
    Ok(collect(services.iter().map(|service| {
        let otp = &service["otp"];
        Record {
            kind: text(otp, "tokenType"),
            // The service's name is its issuer when the code has none of its own.
            issuer: match text(otp, "issuer") {
                "" => text(service, "name"),
                issuer => issuer,
            },
            name: text(otp, "account"),
            secret: text(service, "secret"),
            algorithm: text(otp, "algorithm"),
            digits: number(otp, "digits"),
            period: number(otp, "period"),
            counter: number(otp, "counter"),
        }
    })))
}

/// An andOTP backup: a list of `{"secret", "issuer", "label", "type", ...}`. The label
/// may start with the issuer, as in "GitHub:alex".
fn and_otp(entries: &[Json]) -> Imported {
    collect(entries.iter().map(|entry| {
        let (issuer, label) = (text(entry, "issuer"), text(entry, "label"));
        let (issuer, name) = match strip_issuer(label, issuer) {
            Some(name) => (issuer, name),
            None if issuer.is_empty() => label.split_once(':').unwrap_or(("", label)),
            None => (issuer, label),
        };
        Record {
            kind: text(entry, "type"),
            issuer,
            name,
            secret: text(entry, "secret"),
            algorithm: text(entry, "algorithm"),
            digits: number(entry, "digits"),
            period: number(entry, "period"),
            counter: number(entry, "counter"),
        }
    }))
}

/// A text field of a JSON export, or "" when it is missing.
fn text<'a>(json: &'a Json, key: &str) -> &'a str {
    json.get(key).and_then(Json::as_str).map_or("", str::trim)
}

/// A number field of a JSON export, written as a number or as text.
fn number(json: &Json, key: &str) -> Option<u64> {
    match json.get(key)? {
        Json::String(text) => text.trim().parse().ok(),
        value => value.as_u64(),
    }
}

/// One account of a JSON export, in the terms the exports share.
struct Record<'a> {
    /// totp, hotp or steam, in any letter case.
    kind: &'a str,
    issuer: &'a str,
    name: &'a str,
    secret: &'a str,
    algorithm: &'a str,
    digits: Option<u64>,
    period: Option<u64>,
    counter: Option<u64>,
}

impl Record<'_> {
    /// None for a damaged record, or a type this app doesn't support, such as mOTP.
    fn account(&self) -> Option<Account> {
        let (kind, steam) = match self.kind.to_ascii_lowercase().as_str() {
            "" | "totp" => (Kind::Totp, false),
            "hotp" => (Kind::Hotp, false),
            "steam" => (Kind::Totp, true),
            _ => return None,
        };
        let algorithm = match self.algorithm {
            "" => Algorithm::Sha1,
            name => Algorithm::parse(name)?,
        };
        Account::new(Spec {
            name: if self.name.is_empty() {
                self.issuer.to_owned()
            } else {
                self.name.to_owned()
            },
            issuer: self.issuer.to_owned(),
            secret: self.secret.to_owned(),
            kind,
            algorithm,
            digits: self.digits.map_or(6, |d| u32::try_from(d).unwrap_or(0)),
            // A counter-based account has no period, and a time-based one no counter.
            period: match kind {
                Kind::Totp => self.period.unwrap_or(30),
                Kind::Hotp => 30,
            },
            counter: match kind {
                Kind::Totp => 0,
                Kind::Hotp => self.counter.unwrap_or(0),
            },
            steam,
        })
        .ok()
    }
}

/// The accounts of an export's records, counting those that can't be read.
fn collect<'a>(records: impl Iterator<Item = Record<'a>>) -> Imported {
    let mut import = Imported::default();
    for record in records {
        match record.account() {
            Some(account) => import.accounts.push(account),
            None => import.skipped += 1,
        }
    }
    import
}

enum Value<'a> {
    Int(u64),
    Bytes(&'a [u8]),
}

/// A minimal protocol buffer reader: field number to values, in order.
struct Proto<'a>(Vec<(u64, Value<'a>)>);

impl<'a> Proto<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self> {
        let mut fields = Vec::new();
        let mut offset = 0;
        while offset < bytes.len() {
            let tag = varint(bytes, &mut offset)?;
            let field = tag >> 3;
            if field == 0 {
                return Err(INVALID_EXPORT.into());
            }
            let value = match tag & 7 {
                0 => Value::Int(varint(bytes, &mut offset)?),
                1 => Value::Bytes(take(bytes, &mut offset, 8)?),
                2 => {
                    let length = varint(bytes, &mut offset)?;
                    Value::Bytes(take(bytes, &mut offset, length)?)
                }
                5 => Value::Bytes(take(bytes, &mut offset, 4)?),
                _ => return Err(INVALID_EXPORT.into()),
            };
            fields.push((field, value));
        }
        Ok(Self(fields))
    }

    fn all(&self, field: u64) -> impl Iterator<Item = &Value<'a>> {
        self.0
            .iter()
            .filter(move |(f, _)| *f == field)
            .map(|(_, v)| v)
    }

    fn last(&self, field: u64) -> Option<&Value<'a>> {
        self.all(field).last()
    }

    fn last_int(&self, field: u64) -> Option<u64> {
        match self.last(field) {
            Some(Value::Int(n)) => Some(*n),
            Some(Value::Bytes(_)) => Some(u64::MAX),
            None => None,
        }
    }

    fn last_bytes(&self, field: u64) -> Result<&'a [u8]> {
        match self.last(field) {
            None => Ok(&[]),
            Some(Value::Bytes(bytes)) => Ok(bytes),
            Some(Value::Int(_)) => Err(INVALID_EXPORT.into()),
        }
    }
}

fn take<'a>(bytes: &'a [u8], offset: &mut usize, length: u64) -> Result<&'a [u8]> {
    let length = usize::try_from(length).map_err(|_| INVALID_EXPORT)?;
    if length > bytes.len() - *offset {
        return Err("Incomplete Google Authenticator export.".into());
    }
    *offset += length;
    Ok(&bytes[*offset - length..*offset])
}

fn varint(bytes: &[u8], offset: &mut usize) -> Result<u64> {
    let mut value = 0u64;
    let mut shift = 0;
    while shift <= 63 && *offset < bytes.len() {
        let byte = bytes[*offset];
        *offset += 1;
        if shift == 63 && byte > 1 {
            break;
        }
        value |= u64::from(byte & 127) << shift;
        if byte < 128 {
            return Ok(value);
        }
        shift += 7;
    }
    Err(Error::from(INVALID_EXPORT))
}

/// The largest QR image downloaded from a web address.
const MAX_QR_DOWNLOAD: usize = 5 * 1024 * 1024;

/// Reads a web address typed in place of a setup key. Only `https://` is accepted, so the
/// image can't be read or changed on its way.
pub fn web_address(text: &str) -> Option<Result<&str>> {
    let text = text.trim();
    let lower = text.get(..8).unwrap_or(text).to_ascii_lowercase();
    if lower.starts_with("https://") {
        Some(Ok(text))
    } else if lower.starts_with("http://") {
        Some(Err(
            "Use an https:// address. Plain http images are not downloaded.".into(),
        ))
    } else {
        None
    }
}

/// Downloads a QR image from an `https://` address and reads its accounts.
pub fn download_qr(url: &str) -> std::result::Result<Imported, String> {
    let limit = MAX_QR_DOWNLOAD.to_string();
    let bytes = crate::update::curl_with(
        &[
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "20",
            "--max-filesize",
            &limit,
            "--",
            url,
        ],
        "Could not download the image: curl is not available.",
        "Could not download the image. Check the address and your internet connection.",
    )?;
    if bytes.len() > MAX_QR_DOWNLOAD {
        return Err("Choose an image under 5 MB.".into());
    }
    let link = read_qr_image(&bytes).map_err(|e| e.0)?;
    read_setup_links(&link).map_err(|e| e.0)
}

/// Describes accounts read from the add-account dialog with their current code, so a
/// key can be checked before it is added. A counter-based account shows the code for
/// its starting counter.
pub fn preview(accounts: &[Account], unix_seconds: u64) -> String {
    let Some(first) = accounts.first() else {
        return "No accounts found.".into();
    };
    let code = crate::show_code(first, &first.code(unix_seconds));
    match (accounts.len(), first.kind) {
        (1, Kind::Totp) => format!("Key is valid. Current code: {code}"),
        (1, Kind::Hotp) => format!("Key is valid. Code for counter {}: {code}", first.counter),
        (n, Kind::Totp) => format!("{n} accounts found. {}: {code}", first.title()),
        (n, Kind::Hotp) => format!(
            "{n} accounts found. {}, counter {}: {code}",
            first.title(),
            first.counter
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_web_addresses() {
        assert_eq!(
            web_address(" https://example.com/qr.png ").map(|r| r.unwrap()),
            Some("https://example.com/qr.png")
        );
        assert!(web_address("HTTPS://example.com/qr.png").is_some_and(|r| r.is_ok()));
        assert!(web_address("http://example.com/qr.png").is_some_and(|r| r.is_err()));
        assert!(web_address("JBSWY3DPEHPK3PXP").is_none());
        assert!(web_address("otpauth://totp/a?secret=JBSWY3DPEHPK3PXP").is_none());
    }

    #[test]
    fn reads_a_small_qr_code_on_a_large_screen() {
        const LINK: &str = "otpauth://totp/GitHub:alex?secret=JBSWY3DPEHPK3PXP";
        // Each module is three pixels wide, and about one after downscaling.
        const MODULE: u32 = 3;
        let code = qrcode::QrCode::new(LINK).unwrap();
        let width = code.width() as u32;
        let mut screen = image::GrayImage::from_pixel(3840, 2160, image::Luma([255]));
        for (i, color) in (0u32..).zip(code.to_colors()) {
            if color == qrcode::Color::Dark {
                let (x, y) = (i % width * MODULE + 2000, i / width * MODULE + 900);
                for (dx, dy) in (0..MODULE).flat_map(|dy| (0..MODULE).map(move |dx| (dx, dy))) {
                    screen.put_pixel(x + dx, y + dy, image::Luma([0]));
                }
            }
        }
        let screen = image::DynamicImage::ImageLuma8(screen);
        assert_eq!(read_qr(screen).unwrap(), LINK);
        let empty = image::DynamicImage::new_luma8(2000, 100);
        assert!(read_qr(empty).is_err());
    }

    #[test]
    fn previews_codes_without_advancing_counters() {
        let totp =
            Account::from_uri("otpauth://totp/GitHub:alex?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ")
                .unwrap();
        // RFC 6238's first SHA-1 test vector, 94287082, cut to six digits.
        assert_eq!(
            preview(std::slice::from_ref(&totp), 59),
            "Key is valid. Current code: 287 082"
        );
        let hotp = Account::from_uri(
            "otpauth://hotp/Bank:me?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&counter=1",
        )
        .unwrap();
        // RFC 4226's code for counter 1.
        assert_eq!(
            preview(std::slice::from_ref(&hotp), 0),
            "Key is valid. Code for counter 1: 287 082"
        );
        assert_eq!(hotp.counter, 1);
        assert_eq!(
            preview(&[totp, hotp], 59),
            "2 accounts found. GitHub: 287 082"
        );
    }

    fn field(number: u8, wire: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![(number << 3) | wire];
        if wire == 2 {
            out.push(payload.len() as u8);
        }
        out.extend_from_slice(payload);
        out
    }

    fn migration_link(records: &[Vec<u8>]) -> String {
        let mut payload = Vec::new();
        for record in records {
            payload.extend(field(1, 2, record));
        }
        payload.extend(field(2, 0, &[1]));
        let data = base64::engine::general_purpose::STANDARD.encode(payload);
        format!(
            "otpauth-migration://offline?data={}",
            data.replace('+', "%2B")
        )
    }

    #[test]
    fn imports_totp_and_hotp_accounts_from_a_google_transfer() {
        let totp = [
            field(1, 2, b"Hello!\xde\xad\xbe\xef"),
            field(2, 2, b"Example:alice"),
            field(3, 2, b"Example"),
            field(4, 0, &[2]),
            field(5, 0, &[2]),
            field(6, 0, &[2]),
        ]
        .concat();
        let hotp = [
            field(1, 2, b"12345678901234567890"),
            field(2, 2, b"bob"),
            field(6, 0, &[1]),
            field(7, 0, &[0x96, 0x01]),
        ]
        .concat();
        let import =
            read_setup_links(&format!("# comment\n\n{}\n", migration_link(&[totp, hotp]))).unwrap();
        let accounts = import.accounts;
        assert_eq!((accounts.len(), import.skipped), (2, 0));
        let (a, b) = (&accounts[0], &accounts[1]);
        assert_eq!((a.issuer.as_str(), a.name.as_str()), ("Example", "alice"));
        assert_eq!(
            (a.kind, a.algorithm, a.digits),
            (Kind::Totp, Algorithm::Sha256, 8)
        );
        assert_eq!(a.secret, encode_secret(b"Hello!\xde\xad\xbe\xef"));
        assert_eq!(
            (b.name.as_str(), b.kind, b.counter),
            ("bob", Kind::Hotp, 150)
        );
    }

    #[test]
    fn reads_setup_link_files() {
        let import = read_setup_links(
            "\u{feff}otpauth://totp/A?secret=JBSWY3DP\r\n  # skipped\n\notpauth://hotp/B?secret=JBSWY3DP&counter=3\n",
        )
        .unwrap();
        assert_eq!(import.accounts.len(), 2);
        assert!(read_setup_links("# nothing\n").is_err());
        assert!(read_setup_links("not a link").is_err());
    }

    #[test]
    fn rejects_damaged_transfers() {
        for link in [
            "otpauth-migration://offline",
            "otpauth-migration://offline?data=%%%",
            "otpauth-migration://offline?data=CgM",
        ] {
            assert!(read_setup_links(link).is_err(), "{link}");
        }
        let unsupported = [field(1, 2, b"abc"), field(2, 2, b"x"), field(6, 0, &[9])].concat();
        assert!(read_setup_links(&migration_link(&[unsupported])).is_err());
    }

    #[test]
    fn skips_bad_records_in_a_google_transfer() {
        let good = [field(1, 2, b"12345678901234567890"), field(2, 2, b"alex")].concat();
        let unsupported = [field(1, 2, b"abc"), field(2, 2, b"x"), field(6, 0, &[9])].concat();
        let damaged = field(2, 2, &[0xff, 0xfe]);
        let good = [good, field(6, 0, &[2])].concat();
        let import = read_setup_links(&migration_link(&[unsupported, good, damaged])).unwrap();
        assert_eq!(import.skipped, 2);
        assert_eq!(import.accounts.len(), 1);
        assert_eq!(import.accounts[0].name, "alex");
    }

    #[test]
    fn imports_aegis_exports() {
        let export = r#"{"version": 1, "header": {"slots": null, "params": null},
            "db": {"version": 2, "entries": [
                {"type": "totp", "name": "alex", "issuer": "GitHub", "info":
                    {"secret": "JBSWY3DPEHPK3PXP", "algo": "SHA256", "digits": 8, "period": 30}},
                {"type": "hotp", "name": "bob", "issuer": "", "info":
                    {"secret": "GEZDGNBVGY3TQOJQ", "algo": "SHA1", "digits": 6, "counter": 5}},
                {"type": "steam", "name": "gamer", "issuer": "Steam", "info":
                    {"secret": "GEZDGNBVGY3TQOJQ", "algo": "SHA1", "digits": 5, "period": 30}},
                {"type": "motp", "name": "old", "issuer": "", "info":
                    {"secret": "abcd", "pin": "1234", "algo": "MD5", "digits": 6, "period": 10}}
            ]}}"#;
        let import = read_setup_links(export).unwrap();
        assert_eq!((import.accounts.len(), import.skipped), (3, 1));
        let [a, b, c] = &import.accounts[..] else {
            unreachable!()
        };
        assert_eq!((a.issuer.as_str(), a.name.as_str()), ("GitHub", "alex"));
        assert_eq!((a.algorithm, a.digits), (Algorithm::Sha256, 8));
        assert_eq!((b.name.as_str(), b.kind, b.counter), ("bob", Kind::Hotp, 5));
        assert!(c.steam && c.kind == Kind::Totp);

        let encrypted = r#"{"version": 1, "header": {"slots": [{"type": 1}], "params": {}},
            "db": "c2VjcmV0"}"#;
        assert_eq!(read_setup_links(encrypted).unwrap_err().0, AEGIS_ENCRYPTED);
    }

    #[test]
    fn imports_2fas_backups() {
        let backup = r#"{"schemaVersion": 4, "services": [
            {"name": "GitHub", "secret": "JBSWY3DPEHPK3PXP", "otp":
                {"account": "alex", "digits": 6, "period": 30, "algorithm": "SHA1",
                 "tokenType": "TOTP"}},
            {"name": "Steam", "secret": "GEZDGNBVGY3TQOJQ", "otp":
                {"account": "gamer", "issuer": "Steam", "digits": 5, "tokenType": "STEAM"}},
            {"name": "Bank", "secret": "not a key!", "otp": {"tokenType": "TOTP"}}
        ]}"#;
        let import = read_setup_links(backup).unwrap();
        assert_eq!((import.accounts.len(), import.skipped), (2, 1));
        let (a, b) = (&import.accounts[0], &import.accounts[1]);
        assert_eq!((a.issuer.as_str(), a.name.as_str()), ("GitHub", "alex"));
        assert!(b.steam && b.name == "gamer");

        let encrypted = r#"{"schemaVersion": 4, "services": [], "servicesEncrypted": "abc:def"}"#;
        assert_eq!(
            read_setup_links(encrypted).unwrap_err().0,
            TWO_FAS_ENCRYPTED
        );
    }

    #[test]
    fn imports_andotp_backups() {
        let backup = r#"[
            {"secret": "JBSWY3DPEHPK3PXP", "issuer": "GitHub", "label": "GitHub:alex",
             "digits": 6, "type": "TOTP", "algorithm": "SHA1", "period": 30},
            {"secret": "GEZDGNBVGY3TQOJQ", "issuer": "", "label": "Bank:me", "digits": 8,
             "type": "HOTP", "algorithm": "SHA512", "counter": 3},
            {"secret": "GEZDGNBVGY3TQOJQ", "label": "plain", "type": "TOTP"},
            {"secret": "ABCDEF", "label": "phone", "type": "MOTP"}
        ]"#;
        let import = read_setup_links(backup).unwrap();
        assert_eq!((import.accounts.len(), import.skipped), (3, 1));
        let labels: Vec<(&str, &str)> = import
            .accounts
            .iter()
            .map(|a| (a.issuer.as_str(), a.name.as_str()))
            .collect();
        assert_eq!(labels, [("GitHub", "alex"), ("Bank", "me"), ("", "plain")]);
        let bank = &import.accounts[1];
        assert_eq!(
            (bank.kind, bank.algorithm, bank.digits, bank.counter),
            (Kind::Hotp, Algorithm::Sha512, 8, 3)
        );
    }

    #[test]
    fn rejects_unknown_or_empty_json() {
        for text in [
            r#"{"accounts": []}"#,
            "{not json",
            "[]",
            r#"[{"secret": "ABCDEF", "label": "phone", "type": "MOTP"}]"#,
        ] {
            assert!(read_setup_links(text).is_err(), "{text}");
        }
    }
}
