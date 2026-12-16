# Development image: Rust plus the libraries the Linux build links against.
# Nothing is copied in; the project folder is mounted at /work by compose.yaml.
FROM rust:1-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        pkg-config libfontconfig1-dev libfreetype-dev fonts-inter \
    && rm -rf /var/lib/apt/lists/*

# Screenshots use Inter, close to the system UI fonts the app gets on Windows and macOS.
RUN printf '%s\n' '<?xml version="1.0"?>' '<!DOCTYPE fontconfig SYSTEM "fonts.dtd">' \
        '<fontconfig><alias><family>sans-serif</family><prefer><family>Inter</family></prefer></alias></fontconfig>' \
        > /etc/fonts/local.conf

# Clippy and rustfmt for checks; the Windows target to type-check Windows-only code.
RUN rustup component add clippy rustfmt \
    && rustup target add x86_64-pc-windows-msvc \
    && chmod -R a+w "$RUSTUP_HOME" "$CARGO_HOME"

WORKDIR /work
