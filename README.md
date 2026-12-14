# Portable Authenticator

An offline two-factor code manager for Windows, Linux, and macOS. It ships as a single file with no installer, and keeps its encrypted vault beside the app, so you can carry both on a USB drive.

![Portable Authenticator showing account cards with live countdowns](docs/screenshots/accounts.png)

| Unlock | Add an account | Recovery codes | Vault settings |
| --- | --- | --- | --- |
| ![Lock screen asking for the vault password](docs/screenshots/unlock.png) | ![Dialog for adding an account from a key, link, or QR image](docs/screenshots/add-account.png) | ![Recovery codes for an account, with used codes checked off](docs/screenshots/recovery.png) | ![Settings for backups, imports, and the vault password](docs/screenshots/settings.png) |

## Contents

- [Features](#features)
- [Download](#download)
- [Using the app](#using-the-app)
- [Where the vault is kept](#where-the-vault-is-kept)
- [Security](#security)
- [Build from source](#build-from-source)
- [Releases](#releases)

## Features

- Time-based (TOTP) and counter-based (HOTP) codes with SHA-1, SHA-256, or SHA-512 and six to nine digits.
- Add accounts from a Base32 key, an `otpauth://` link, a QR image, or a Google Authenticator transfer.
- Recovery codes for each account, kept encrypted in the vault: paste or import them, copy one, mark it used, or save the list to a file.
- Search, favorites, renaming, and reordering.
- Encrypted backups, plain-text export of setup links, and import of both.
- Optional password: create a vault without one, and add or remove a password later.
- A single small executable that draws its window without a GPU, so it also runs in virtual machines and remote sessions.

## Download

Get the file for your computer from the [Releases page](https://github.com/jmazyar/portable-authenticator/releases).

| Platform | File |
| --- | --- |
| Windows 10 and 11 | `portable-authenticator-windows-x64.exe`, or `-arm64.exe` for ARM devices |
| Linux | `portable-authenticator-linux-x64.tar.gz`, or `-arm64.tar.gz` |
| macOS 11 and later | `portable-authenticator-macos-universal.zip` |

Put the file in a folder you can write to, then open it. The files are unsigned:

- **Windows:** if SmartScreen warns, choose **More info**, then **Run anyway**.
- **macOS:** move the app out of Downloads first, then Control-click it and choose **Open** the first time.
- **Linux:** extract the archive and run `portable-authenticator`. Fontconfig and FreeType are needed, and desktop distributions include them.

## Using the app

- **Add account** accepts a Base32 key, an `otpauth://` link, or a QR image. It also reads Google Authenticator transfer links and QR images. Import each QR image of a multi-image transfer.
- **Vault settings → Import setup links** reads a text file with one setup link per line. Blank lines and lines beginning with `#` are ignored.
- Time-based codes refresh automatically. The copy button on a counter-based account generates the next code and saves the new counter before copying. Copied codes are cleared from the clipboard after 30 seconds.
- The menu on each account lets you edit, star, move, or remove it. Search matches account names and issuers.
- **Recovery codes** in the account menu keeps the backup codes a service gives you when you turn on two-factor sign-in. Paste them or import the text file the service offers. Check a code once you have used it. **Save to file** writes the list as plain text, for example to store in a password manager.
- **Vault settings** also saves encrypted backups, imports them, exports setup links, and sets, changes, or removes the vault password.

## Where the vault is kept

The vault, `authenticator.vault`, sits beside the executable, or beside **Portable Authenticator.app** on macOS. Nothing is written to system folders. **Vault settings** shows the full path.

- Keep the app in a folder you can write to. In a read-only location such as `Program Files`, the lock screen asks you to move the app or choose a vault folder.
- **Choose vault folder** on the lock screen opens or creates `authenticator.vault` in another folder.
- To always use another vault, pass its path as the first argument: `portable-authenticator /path/to/authenticator.vault`.
- To move a vault, close the app and copy the `.vault` file. The `.lock` and `.tmp` files beside it belong to the running app.

## Security

- The vault is encrypted with AES-256-GCM. The key comes from your password through PBKDF2-HMAC-SHA256 with 600,000 rounds.
- Keep a copy of your password. Without it, the vault and its backups cannot be opened.
- A vault without a password is still stored encrypted, but anyone with the file can open it. Use this only on devices you control.
- Exported setup links and saved recovery-code files are plain text. Delete them once you have stored them somewhere safe. Setup links do not include recovery codes; encrypted backups do.

## Build from source

Builds run in Docker, so nothing else needs to be installed. From the project folder:

```sh
docker compose run --rm check         # formatting, Clippy, Windows type-check, and tests
docker compose run --rm build         # optimized Linux binary in target/release/
docker compose run --rm screenshots   # regenerate the images in docs/screenshots/
docker compose run --rm shell         # a shell with the Rust toolchain
```

Windows and macOS executables are built by the release workflow on GitHub. To build without Docker, install Rust 1.89 or later and, on Linux, the Fontconfig and FreeType development packages, then run `cargo build --release`.

The code is in [src/](src/) for the vault, codes, imports, and app logic, and [ui/](ui/) for the Slint interface.

## Releases

Raise the version in `Cargo.toml` and push to `main`. The workflow checks and builds every platform, tags the commit, and publishes the release on the [Releases page](https://github.com/jmazyar/portable-authenticator/releases) with a downloads table and checksums. See [release instructions](docs/releases.md).
