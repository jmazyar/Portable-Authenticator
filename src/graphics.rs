//! Pictures the app draws itself: QR codes of setup links, and the brand icons of the
//! built-in pack. The screenshot renderer in assets/screenshots includes this file too, so
//! its pictures match the app's.

// The icon pack from assets/icons, as a table of `(slug, title, color, path)` that
// build.rs generates. `path` is SVG path data on a 24×24 grid.
include!(concat!(env!("OUT_DIR"), "/icon_pack.rs"));

/// A brand icon from the pack, as the UI draws it.
pub fn service_icon(&(slug, title, color, path): &(&str, &str, u32, &str)) -> crate::ServiceIcon {
    let [_, r, g, b] = color.to_be_bytes();
    // Relative luminance, to swap brand colors that would vanish on the background.
    let linear = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    crate::ServiceIcon {
        slug: slug.into(),
        title: title.into(),
        path: path.into(),
        color: slint::Color::from_rgb_u8(r, g, b),
        dark: luminance < 0.05,
        light: luminance > 0.75,
    }
}

/// Draws `text` as a QR code, one pixel per module with the standard quiet zone. The
/// window scales it up without smoothing.
pub fn qr_image(text: &str) -> Option<slint::Image> {
    const QUIET: usize = 4;
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let width = code.width();
    let colors = code.to_colors();
    let size = width + 2 * QUIET;
    let mut pixels = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(size as u32, size as u32);
    for (i, pixel) in pixels.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i % size, i / size);
        let inside = (QUIET..QUIET + width).contains(&x) && (QUIET..QUIET + width).contains(&y);
        let dark = inside && colors[(y - QUIET) * width + (x - QUIET)] == qrcode::Color::Dark;
        let value = if dark { 0 } else { 255 };
        *pixel = slint::Rgb8Pixel::new(value, value, value);
    }
    Some(slint::Image::from_rgb8(pixels))
}
