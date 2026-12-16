//! Reading accounts from setup links, Google Authenticator transfers and QR images.

use base64::Engine;

use crate::otp::{Account, Algorithm, Error, Kind, MAX_COUNTER, Result, Spec, Uri, encode_secret};

const INVALID_EXPORT: &str = "Invalid Google Authenticator export.";

/// Reads the text of a QR code in an image file.
const NOT_FOUND: &str = "No readable QR code was found in the image.";

pub fn read_qr_image(bytes: &[u8]) -> Result<String> {
    read_qr(image::load_from_memory(bytes).map_err(|_| NOT_FOUND)?)
}

/// Finds and decodes a QR code anywhere in `image`.
pub fn read_qr(image: image::DynamicImage) -> Result<String> {
    // Large photos decode slowly and gain nothing; QR codes survive downscaling.
    let image = if image.width().max(image.height()) > 1600 {
        image.thumbnail(1600, 1600)
    } else {
        image
    };
    let mut prepared = rqrr::PreparedImage::prepare(image.to_luma8());
    prepared
        .detect_grids()
        .into_iter()
        .find_map(|grid| grid.decode().ok().map(|(_, text)| text))
        .ok_or_else(|| NOT_FOUND.into())
}

/// Reads one setup link per line. Blank lines and lines starting with `#` are skipped.
pub fn read_setup_links(text: &str) -> Result<Vec<Account>> {
    let mut accounts = Vec::new();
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
                accounts.extend(google_export(&uri)?);
                continue;
            }
        }
        accounts.push(Account::from_uri(line)?);
    }
    if accounts.is_empty() {
        return Err("No accounts were found.".into());
    }
    Ok(accounts)
}

fn google_export(uri: &Uri) -> Result<Vec<Account>> {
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
    let mut accounts = Vec::new();
    for record in payload.all(1) {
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
        let name = match label.strip_prefix(&format!("{issuer}:")) {
            Some(rest) if !issuer.is_empty() => rest.to_owned(),
            _ => label,
        };
        let counter = match fields.last(7) {
            None => 0,
            Some(Value::Int(n)) if *n <= MAX_COUNTER => *n,
            _ => return Err("Invalid counter in Google Authenticator export.".into()),
        };
        accounts.push(Account::new(Spec {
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
        })?);
    }
    Ok(accounts)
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
pub fn download_qr(url: &str) -> std::result::Result<Vec<Account>, String> {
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
    let code = crate::format_code(&first.code(unix_seconds));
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
        let accounts =
            read_setup_links(&format!("# comment\n\n{}\n", migration_link(&[totp, hotp]))).unwrap();
        assert_eq!(accounts.len(), 2);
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
        let accounts = read_setup_links(
            "\u{feff}otpauth://totp/A?secret=JBSWY3DP\r\n  # skipped\n\notpauth://hotp/B?secret=JBSWY3DP&counter=3\n",
        )
        .unwrap();
        assert_eq!(accounts.len(), 2);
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
}
