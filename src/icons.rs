//! Account icons: brand icons from the built-in pack in assets/icons, and pictures the
//! person picks, stored in the vault as small PNGs.
//!
//! An account's stored `icon` is empty to pick a pack icon by its issuer automatically,
//! `pack:<slug>` for a chosen pack icon, `none` to show the initial, or a base64 PNG.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::LazyLock;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use image::{DynamicImage, ImageFormat, RgbaImage, imageops};

use crate::files::{file_dialog, read_limited};
use crate::graphics::{PACK, service_icon};
use crate::{background, change_account, find_account, notice, open_dialog};

const PACK_PREFIX: &str = "pack:";
const NO_ICON: &str = "none";

fn pack_icon(slug: &str) -> Option<crate::ServiceIcon> {
    PACK.iter().find(|(s, ..)| *s == slug).map(service_icon)
}

/// Lowercase letters and digits only, so "Booking.com" and "bookingcom" compare equal.
fn simplify(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The simplified title of each pack icon, in the order of `PACK`.
static TITLES: LazyLock<Vec<String>> =
    LazyLock::new(|| PACK.iter().map(|(_, title, ..)| simplify(title)).collect());

/// Pack icons by file name and simplified title. Cards look their icon up often, so this
/// is built once. The first icon in the pack wins when two share a name.
static BY_NAME: LazyLock<HashMap<&str, &'static str>> = LazyLock::new(|| {
    let mut names = HashMap::new();
    for ((slug, ..), title) in PACK.iter().zip(TITLES.iter()) {
        names.entry(*slug).or_insert(*slug);
        names.entry(title.as_str()).or_insert(*slug);
    }
    names
});

/// The pack icon whose name or file name matches an issuer: the whole issuer first, then
/// its first word, so "Google Workspace" finds Google. A first word needs three letters,
/// so the "A" of "A Bank" finds nothing, while an issuer of just "X" still finds X.
pub fn matching(issuer: &str) -> Option<&'static str> {
    let first_word = issuer
        .split([' ', '-', ':', '('])
        .next()
        .unwrap_or_default();
    [(issuer, 1), (first_word, 3)]
        .into_iter()
        .map(|(text, shortest)| (simplify(text), shortest))
        .filter(|(key, shortest)| key.len() >= *shortest)
        .find_map(|(key, _)| BY_NAME.get(key.as_str()).copied())
}

/// What an account card shows: a picture, a pack icon, or neither for the initial.
pub fn look(account: &crate::otp::Account) -> (Option<slint::Image>, Option<crate::ServiceIcon>) {
    let icon = account.icon.as_str();
    if let Some(slug) = icon.strip_prefix(PACK_PREFIX) {
        return (None, pack_icon(slug));
    }
    match icon {
        NO_ICON => (None, None),
        "" => {
            image(&account.id, "");
            (None, matching(&account.issuer).and_then(pack_icon))
        }
        picture => (image(&account.id, picture), None),
    }
}

/// The pack icons whose names contain `query`, for the icon picker.
pub fn search(query: &str) -> Vec<crate::ServiceIcon> {
    let query = simplify(query);
    PACK.iter()
        .zip(TITLES.iter())
        .filter(|((slug, ..), title)| slug.contains(&query) || title.contains(&query))
        .map(|(icon, _)| service_icon(icon))
        .collect()
}

/// Icons are stored at most this many pixels wide and high.
pub const SIZE: u32 = 64;
const UNREADABLE: &str = "Could not read that picture.";

/// Fits a picture into a transparent SIZE×SIZE square and returns it as base64 PNG.
pub fn encode(picture: &DynamicImage) -> Result<String, &'static str> {
    let fitted = picture.resize(SIZE, SIZE, imageops::FilterType::Lanczos3);
    let mut square = RgbaImage::new(SIZE, SIZE);
    let x = (SIZE - fitted.width()) / 2;
    let y = (SIZE - fitted.height()) / 2;
    imageops::overlay(&mut square, &fitted.to_rgba8(), x.into(), y.into());
    let mut png = Vec::new();
    square
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .map_err(|_| UNREADABLE)?;
    Ok(BASE64.encode(png))
}

/// Reads a picture file's bytes and makes an icon of it.
pub fn from_bytes(bytes: &[u8]) -> Result<String, &'static str> {
    encode(&image::load_from_memory(bytes).map_err(|_| UNREADABLE)?)
}

/// Decodes a stored icon.
pub fn decode(icon: &str) -> Option<RgbaImage> {
    let png = BASE64.decode(icon).ok()?;
    image::load_from_memory_with_format(&png, ImageFormat::Png)
        .ok()
        .map(|picture| picture.to_rgba8())
}

thread_local! {
    /// Decoded icons by account id, with the stored text they came from.
    static CACHE: RefCell<HashMap<String, (String, slint::Image)>> = RefCell::new(HashMap::new());
}

/// The image to show for an account, decoded once and then reused. None without an icon.
pub fn image(id: &str, icon: &str) -> Option<slint::Image> {
    if icon.is_empty() {
        CACHE.with(|cache| cache.borrow_mut().remove(id));
        return None;
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((stored, image)) = cache.get(id)
            && stored == icon
        {
            return Some(image.clone());
        }
        let picture = decode(icon)?;
        let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
            picture.as_raw(),
            picture.width(),
            picture.height(),
        );
        let image = slint::Image::from_rgba8(buffer);
        cache.insert(id.to_owned(), (icon.to_owned(), image.clone()));
        Some(image)
    })
}

/// Forgets the decoded icons of accounts for which `keep` is false.
pub fn retain(keep: impl Fn(&str) -> bool) {
    CACHE.with(|cache| cache.borrow_mut().retain(|id, _| keep(id.as_str())));
}

/// Forgets every decoded icon, when the vault is locked.
pub fn clear() {
    CACHE.with(|cache| cache.borrow_mut().clear());
}

thread_local! {
    /// The account whose icon the picker is choosing.
    static PICKING: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Opens the icon picker for an account.
pub fn open_picker(id: &str) {
    let Some(account) = find_account(id) else {
        return;
    };
    PICKING.with(|picking| *picking.borrow_mut() = Some(id.to_owned()));
    let ui = crate::window();
    let current = match account.icon.as_str() {
        icon @ ("" | NO_ICON) => icon.to_owned(),
        icon if icon.starts_with(PACK_PREFIX) => icon.to_owned(),
        _ => "picture".to_owned(),
    };
    let auto = matching(&account.issuer).and_then(pack_icon);
    ui.set_icon_account(account.title().into());
    ui.set_icon_current(current.into());
    ui.set_has_auto_icon(auto.is_some());
    ui.set_auto_icon(auto.unwrap_or_default());
    ui.set_icon_query(slint::SharedString::new());
    search_changed();
    open_dialog(crate::DialogKind::Icon);
}

/// Shows the pack icons matching the picker's search text.
pub fn search_changed() {
    let ui = crate::window();
    let choices = search(&ui.get_icon_query());
    ui.set_icon_choices(slint::ModelRc::new(slint::VecModel::from(choices)));
}

/// Applies the picker's choice: "auto", "none", "picture" or a pack icon's slug.
pub fn chosen(choice: &str) {
    let Some(id) = PICKING.with(|picking| picking.borrow_mut().take()) else {
        return;
    };
    crate::close_dialog();
    match choice {
        "auto" => set(&id, String::new()),
        "none" => set(&id, NO_ICON.to_owned()),
        "picture" => choose(&id),
        slug => set(&id, format!("{PACK_PREFIX}{slug}")),
    }
}

/// Lets the person pick a picture for an account.
pub fn choose(id: &str) {
    let Some(path) = file_dialog("Change icon")
        .add_filter("Pictures", &["png", "jpg", "jpeg", "bmp", "ico", "webp"])
        .add_filter("All files", &["*"])
        .pick_file()
    else {
        return;
    };
    let id = id.to_owned();
    background(
        move || {
            read_limited(
                &path,
                10 * 1024 * 1024,
                "Choose a picture under 10 MB.",
                UNREADABLE,
            )
            .and_then(|bytes| from_bytes(&bytes).map_err(str::to_owned))
        },
        move |result| match result {
            Ok(icon) => set(&id, icon),
            Err(message) => notice(&message),
        },
    );
}

/// Sets an account's stored icon (see the module notes for its forms).
pub fn set(id: &str, icon: String) {
    change_account(id, |account| account.icon = icon);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_pack_icons_from_issuers() {
        assert_eq!(matching("GitHub"), Some("github"));
        assert_eq!(matching("github"), Some("github"));
        assert_eq!(matching("Booking.com"), Some("bookingdotcom"));
        assert_eq!(matching("Google Workspace"), Some("google"));
        assert_eq!(matching("My Bank"), None);
        assert_eq!(matching("A Bank"), None);
        assert_eq!(matching("X"), Some("x"));
        assert_eq!(matching(""), None);
        // Every icon in the pack can be found by its own name.
        for (slug, title, ..) in PACK {
            assert!(matching(title).is_some(), "{slug} has no match for {title}");
        }
    }

    #[test]
    fn fits_pictures_into_a_transparent_square() {
        // A wide red picture keeps its shape, centered with transparent bands.
        let wide = DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            200,
            100,
            image::Rgba([255, 0, 0, 255]),
        ));
        let icon = encode(&wide).unwrap();
        let square = decode(&icon).unwrap();
        assert_eq!(square.dimensions(), (SIZE, SIZE));
        assert_eq!(square.get_pixel(32, 32).0, [255, 0, 0, 255]);
        assert_eq!(square.get_pixel(32, 2).0[3], 0);
        assert_eq!(square.get_pixel(32, 61).0[3], 0);

        // Encoding the decoded icon again gives the same picture.
        let again = encode(&DynamicImage::ImageRgba8(square.clone())).unwrap();
        assert_eq!(decode(&again).unwrap(), square);

        // Files are read in any supported format.
        let mut png = Vec::new();
        wide.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        assert_eq!(decode(&from_bytes(&png).unwrap()).unwrap(), square);
        assert!(from_bytes(b"not a picture").is_err());
        assert!(decode("not base64!").is_none());
    }
}
