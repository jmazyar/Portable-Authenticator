use std::fmt::Write as _;
use std::path::Path;

fn main() {
    slint_build::compile("ui/app.slint").expect("the UI compiles");
    icon_pack();

    // Give the Windows executable its icon, version details and manifest.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/app_icon.ico");
        println!("cargo:rerun-if-changed=assets/app.manifest");
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("assets/app_icon.ico")
            .set_manifest_file("assets/app.manifest")
            .set("ProductName", "Portable Authenticator")
            .set("FileDescription", "Portable Authenticator")
            .set("OriginalFilename", "portable-authenticator.exe")
            .set("LegalCopyright", "Portable Authenticator contributors");
        // The app has no version. Without these, the file's details would show 0.0.0.
        resource.set("FileVersion", "").set("ProductVersion", "");
        if let Err(error) = resource.compile() {
            // Cross-compiling without a resource compiler still produces a working app.
            if cfg!(windows) {
                panic!("could not embed Windows resources: {error}");
            }
            println!("cargo:warning=Windows resources were not embedded: {error}");
        }
    }
}

/// Turns the SVG files in assets/icons into a table of service icons:
/// `(slug, title, color, path)`, where `path` is SVG path data on a 24×24 grid.
fn icon_pack() {
    let folder = Path::new("assets/icons");
    println!("cargo:rerun-if-changed={}", folder.display());
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .expect("assets/icons exists")
        .map(|entry| entry.expect("assets/icons is readable").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "svg"))
        .collect();
    files.sort();
    let mut table = String::from("pub static PACK: &[(&str, &str, u32, &str)] = &[\n");
    for file in &files {
        let slug = file.file_stem().unwrap().to_string_lossy();
        let svg = std::fs::read_to_string(file).expect("icon files are text");
        let fail = |what: &str| -> ! { panic!("{} has no {what}", file.display()) };
        let title =
            unescape(between(&svg, "<title>", "</title>").unwrap_or_else(|| fail("<title>")));
        let color = between(&svg, "fill=\"#", "\"")
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .unwrap_or_else(|| fail("fill=\"#RRGGBB\" color"));
        let path = between(&svg, " d=\"", "\"").unwrap_or_else(|| fail("path d=\"...\""));
        if svg.matches("<path").count() != 1 {
            fail("single <path>");
        }
        writeln!(table, "    ({slug:?}, {title:?}, 0x{color:06X}, {path:?}),").unwrap();
    }
    table.push_str("];\n");
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("icon_pack.rs");
    std::fs::write(out, table).expect("the icon table can be written");
}

/// The text between the first `start` and the next `end`.
fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let rest = &text[text.find(start)? + start.len()..];
    Some(&rest[..rest.find(end)?])
}

/// Replaces XML character references, as in "AT&amp;T".
fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(semicolon) = rest.find(';') else {
            break;
        };
        let entity = &rest[1..semicolon];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|n| n.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &rest[semicolon + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}
