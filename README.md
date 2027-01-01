<h1 align="center"><img src="assets/app_icon.svg" width="40" align="absmiddle" alt=""> Portable Authenticator</h1>

<p align="center">
  An offline two-factor code manager in a single file, with no installer.<br>
  Your encrypted vault and settings stay in a folder <b>beside the app</b>, so you can carry everything on a USB drive.
</p>

<p align="center">
  <a href="https://github.com/jmazyar/portable-authenticator/releases"><img alt="Downloads" src="https://img.shields.io/github/downloads/jmazyar/portable-authenticator/total?label=downloads&color=brightgreen"></a>
  <a href="https://www.rust-lang.org/"><img alt="Built with Rust" src="https://img.shields.io/badge/built%20with-Rust-CE422B?logo=rust&logoColor=white"></a>
  <a href="https://slint.dev/"><img alt="Built with Slint" src="https://img.shields.io/badge/built%20with-Slint-2379F4?logo=slint&logoColor=white"></a>
</p>

<p align="center">
  <a href="#download"><img alt="Download" height="50" src="https://img.shields.io/badge/%E2%AC%87%20Download-16A34A?style=for-the-badge&logo=github&logoColor=white"></a>
</p>

<p align="center">
  <a href="https://github.com/sponsors/jmazyar"><img alt="Sponsor" src="https://img.shields.io/badge/Sponsor-EA4AAA?style=for-the-badge&logo=githubsponsors&logoColor=white"></a>
  <a href="https://paypal.me/JMazyar"><img alt="Donate with PayPal" src="https://img.shields.io/badge/PayPal-003087?style=for-the-badge&logo=paypal&logoColor=white"></a>
</p>

<p align="center">
  <img src="assets/screenshots/accounts-light.png" height="360" alt="Portable Authenticator in the light theme, showing account cards with service icons, shown and hidden codes">
  <img src="assets/screenshots/narrow.png" height="360" alt="The app in a narrow window, just after a code was copied">
</p>

<details>
<summary>More screenshots</summary>

<p align="center">
  <img src="assets/screenshots/accounts.png" width="720" alt="The same accounts in the dark theme">
</p>
<p align="center">
  <img src="assets/screenshots/unlock.png" width="360" alt="Lock screen asking for the vault password">
  <img src="assets/screenshots/add-account.png" width="360" alt="Dialog for adding an account from a key, link, QR image, or the screen, with Verify">
</p>
<p align="center">
  <img src="assets/screenshots/icon-picker.png" width="360" alt="Icon picker with automatic, initial, and picture options above a searchable grid of service icons">
  <img src="assets/screenshots/secret.png" width="360" alt="The setup key of an account as a QR code and grouped text, with copy buttons">
</p>
<p align="center">
  <img src="assets/screenshots/recovery.png" width="360" alt="Recovery codes for an account, with used codes checked off">
  <img src="assets/screenshots/settings.png" width="360" alt="Settings for backups, the vault password, automatic locking, appearance, card size, and updates">
</p>

</details>

## Contents

- [Features](#features)
- [Download](#download)
- [Using the app](#using-the-app)
- [Where the vault is kept](#where-the-vault-is-kept)
- [Security](#security)
- [Build from source](#build-from-source)

## Features

- Time-based (TOTP) and counter-based (HOTP) codes with SHA-1, SHA-256, or SHA-512 and six to nine digits, and Steam Guard's five-letter codes.
- Add accounts from a Base32 key, an `otpauth://` link, a QR image, a QR code on screen, or a Google Authenticator transfer, or import the unencrypted export of Aegis, 2FAS, or andOTP.
- Codes stay hidden until you click them, then show and copy. Choose **Always show code** for accounts you use often. In a code's last five seconds, the next code appears beside it.
- **Show setup key** displays an account's key and QR code, to add it to another authenticator.
- An optional password for single accounts, on top of the vault password, and an icon for each account: one of 436 built-in service icons, found from the issuer automatically, or a picture of your choice.
- Recovery codes for each account, kept encrypted in the vault: paste or import them, copy one, mark it used, or save the list to a file.
- Search, favorites, renaming, and drag-and-drop reordering.
- Encrypted backups, plain-text export of setup links, and import of both.
- Optional password: create a vault without one, and add or remove a password later. A protected vault can lock itself after 1, 5, or 15 minutes without use.
- Light and dark themes that follow your system, or a fixed choice, in a window with a slim title bar of its own.
- Options to keep the window on top of other windows and to start minimized.
- Updates from GitHub with one click, checked against their published checksums.
- Copied codes are kept out of clipboard history and cloud clipboard sync, and cleared after 30 seconds.
- Keyboard shortcuts: **Ctrl+F** search, **Ctrl+N** add an account, **Ctrl+L** lock, **Ctrl+1**, **2**, **3** small, medium, or large cards (**Cmd** on macOS).
- One copy at a time for each folder: opening the app again brings the running window to the front, while a copy in another folder runs on its own with its own vault.
- A single small executable that draws its window without a GPU, so it also runs in virtual machines and remote sessions.

## Download

Download the file for your computer from the [latest release](https://github.com/jmazyar/portable-authenticator/releases/latest):

| Platform | File |
| --- | --- |
| Windows 10 and 11 | [x64](https://github.com/jmazyar/portable-authenticator/releases/latest/download/portable-authenticator-windows-x64.exe) or [ARM64](https://github.com/jmazyar/portable-authenticator/releases/latest/download/portable-authenticator-windows-arm64.exe) |
| Linux | [x64](https://github.com/jmazyar/portable-authenticator/releases/latest/download/portable-authenticator-linux-x64.tar.gz) or [ARM64](https://github.com/jmazyar/portable-authenticator/releases/latest/download/portable-authenticator-linux-arm64.tar.gz) |
| macOS 11 and later | [Universal](https://github.com/jmazyar/portable-authenticator/releases/latest/download/portable-authenticator-macos-universal.zip) |

The links always give the newest files. If one does not work, the [newest release](https://github.com/jmazyar/portable-authenticator/releases/latest) has no file for that system.

Put the file in a folder you can write to, then open it. The files are unsigned:

- **Windows:** if SmartScreen warns, choose **More info**, then **Run anyway**.
- **macOS:** move the app out of Downloads first, then Control-click it and choose **Open** the first time.
- **Linux:** extract the archive and run `portable-authenticator`. Fontconfig and FreeType are needed, and desktop distributions include them.

## Using the app

- **Add account** accepts a Base32 key, an `otpauth://` link, a QR image, a QR image pasted as a `data:image/...;base64,` address, or the `https://` address of a QR image, which the app downloads (up to 5 MB). It also reads Google Authenticator transfer links and QR images. Import each QR image of a multi-image transfer. Accounts in a transfer that can't be read are skipped, and the app says how many. **Verify** checks the key and shows its current code, or a counter-based account's code for the starting counter, without adding the account.
- When an imported account has the same issuer and name as one in the vault, its name gets a number, such as **alex (2)**. Accounts already in the vault, with the same key and settings under any name, are skipped.
- Steam Guard accounts show five-letter codes. They are read from links with `encoder=steam`, as other authenticators export them, and exported the same way.
- **Scan screen** in the same dialog reads a QR code shown on screen, such as on a website's two-factor setup page. Select the area with the code using your system's screenshot tool: the Snipping Tool overlay on Windows, the area selection on macOS, or your desktop's screenshot dialog on Linux. The capture is used only for the scan; the app clears it from the clipboard. On macOS, allow **Screen Recording** for the app the first time. On Windows, the Snipping Tool may also keep its own copy if its automatic saving is on.
- **Vault settings → Import setup links** reads a text file with one setup link per line. Blank lines and lines beginning with `#` are ignored. It also reads the JSON export of Aegis (exported without encryption), 2FAS (a `.2fas` backup saved without a password), and andOTP (a plain JSON backup). Account types the app doesn't support, such as mOTP, are skipped and counted.
- Codes are hidden until you click them. Clicking a hidden code, or its button, shows the current code for 10 seconds. On a counter-based account it generates the next code and saves the new counter first. While a code is shown, clicking it copies it again. Double-clicking a card copies its current code without showing it; a counter-based account copies the code it last generated.
- **Copy codes automatically**, on by default in **Vault settings**, copies a code as soon as you click to show it. Copied codes are kept out of Windows clipboard history and cloud sync, and out of clipboard managers on macOS and Linux that honor the request. They are cleared from the clipboard after 30 seconds.
- **Always show code** in the account menu keeps a time-based account's code visible, with its countdown. In the last five seconds before a shown code changes, the next code appears small beside it, so a code about to expire isn't used.
- **Edit account** on a counter-based account also shows its counter. If its codes stop working because the counter got out of step with the service, for example after generating codes elsewhere, set the counter to the service's value. An account with its own password asks for that password first.
- **Show setup key** in the account menu shows the account's key, grouped in fours, and its QR code, so you can add the account to another authenticator. **Copy key** and **Copy link** copy the key or the full `otpauth://` link. A protected vault asks for its password first, and an account with its own password asks for that one.
- The menu on each account also lets you edit, star, move, or remove it. Search matches account names and issuers.
- **Set password…** in the account menu gives one account its own password. Its key and recovery codes stay encrypted, in the vault file and in memory, until you enter that password to show a code, see the setup key, edit the account, or open its recovery codes. The code is hidden again after 10 seconds. **Export setup links** leaves such accounts out and names them; encrypted backups keep them encrypted.
- Accounts show the icon of their service when the issuer matches one of the built-in icons, such as GitHub or Google. **Change icon…** in the account menu picks another one: search the built-in icons, choose **Initial** for the first letter, **Automatic** to go back to the matched icon, or **Picture…** for an image file of your own, stored in the vault and shrunk to 64×64. The built-in icons come from [Simple Icons](https://simpleicons.org); see [assets/icons](assets/icons/README.md) for which are included and how to add one.
- Drag a card by its name or an empty spot to put it somewhere else in the list. **Move up** and **Move down** in the account menu do the same from the keyboard.
- **Recovery codes** in the account menu keeps the backup codes a service gives you when you turn on two-factor sign-in. Paste them or import the text file the service offers. Check a code once you have used it. **Save to file** writes the list as plain text, for example to store in a password manager.
- **Vault settings → Appearance** chooses the system, light, or dark theme, and small, medium, or large cards. The lock screen has a button that switches between light and dark. **Keep window on top** shows the app above other windows while you copy codes. These settings, and the window's size, are remembered for the next start.
- **Start minimized** opens the app in the taskbar. The `--minimized` argument does the same for one start, for example in a startup shortcut.
- **Check for updates**, on by default, asks GitHub for a newer build a few seconds after the app starts. When there is one, a banner offers **Update**. The app downloads the file for your computer, checks it against the release's SHA-256 checksums, replaces itself, and restarts. **Vault settings** also has **Check now**. Apart from downloading a QR image from an address you enter, this is the only time the app itself uses the network; it runs the system `curl`, included in Windows 10 and later, macOS, and most Linux desktops. Development builds don't check.
- The window has its own title bar. Drag it to move the window, and double-click it to maximize. On Windows and Linux, drag the window's edges to resize it. macOS keeps its round buttons.
- **Vault settings** also saves encrypted backups, imports them, exports setup links, and sets, changes, or removes the vault password.
- **Lock after inactivity** in **Vault settings**, off by default, locks a vault that has a password once the app has had no keyboard or mouse input for 1, 5, or 15 minutes, and after the computer has slept for that long or more than two minutes. It waits for work in progress, such as an unlock or import, to finish. **Lock vault** and **Ctrl+L** lock it at any time.

## Where the vault is kept

Everything the app saves goes in one folder, **Portable Authenticator Data**, beside the executable, or beside **Portable Authenticator.app** on macOS. Nothing is written to system folders. The folder appears when the app starts, and holds:

| File | Contents |
| --- | --- |
| `authenticator.vault` | Your accounts and recovery codes, encrypted. **Vault settings** shows its full path. |
| `settings.json` | The theme, the other options in **Vault settings**, and the window size. Nothing secret. |
| `authenticator.vault.lock` | Present while the app runs, so two copies can't change the vault at once. |
| `update/` | A downloaded update, removed after it is installed. |

To back up or move everything, copy the app together with this folder.

- Keep the app in a folder you can write to. In a read-only location such as `Program Files`, the lock screen asks you to move the app or choose a vault folder.
- **Choose vault folder** on the lock screen opens or creates `authenticator.vault` in another folder.
- To always use another vault, pass its path as the first argument: `portable-authenticator /path/to/authenticator.vault`.
- To move only the vault, close the app and copy the `.vault` file. The `.lock` and `.tmp` files beside it belong to the running app.

## Security

- The vault is encrypted with AES-256-GCM. The key comes from your password through PBKDF2-HMAC-SHA256 with 600,000 rounds.
- Keep a copy of your password. Without it, the vault and its backups cannot be opened.
- A vault without a password is still stored encrypted, but anyone with the file can open it. Use this only on devices you control.
- Exported setup links and saved recovery-code files are plain text. Delete them once you have stored them somewhere safe. Setup links do not include recovery codes; encrypted backups do.

## Build from source

### Built with

| Part | Technology |
| --- | --- |
| Language | Rust (2024 edition) |
| Interface | [Slint](https://slint.dev/) markup in [ui/](ui/), drawn by Slint's software renderer, so no GPU is needed |
| Encryption | [RustCrypto](https://github.com/RustCrypto) crates: AES-256-GCM, PBKDF2-HMAC-SHA256, HMAC-SHA1/SHA256/SHA512 |
| QR images | [rqrr](https://crates.io/crates/rqrr) and [image](https://crates.io/crates/image) to read them, [qrcode](https://crates.io/crates/qrcode) to draw them |
| Service icons | [Simple Icons](https://simpleicons.org) (CC0), built into the executable |
| File dialogs and clipboard | [rfd](https://crates.io/crates/rfd) and [arboard](https://crates.io/crates/arboard) |

### Build

Windows, Linux, and macOS executables are built by the Build/Release workflow on GitHub. It publishes them as the only release, in place of the one before. To build locally, install Rust 1.89 or later and, on Linux, the Fontconfig and FreeType development packages, then run `cargo build --release`.

### Project layout

| Folder | Contents |
| --- | --- |
| [src/](src/) | The app in Rust. `main.rs` holds the app state, opening and locking the vault, and the window's callbacks. The parts: `accounts.rs` (cards and their menu), `reorder.rs` (drag and drop), `dialogs.rs`, `clipboard.rs`, `icons.rs` and `graphics.rs` (icons and QR codes), `vault.rs` and `protect.rs` (encryption), `otp.rs` (codes), `imports.rs` and `dedupe.rs` (adding accounts without duplicates), `files.rs`, `recovery.rs`, `capture.rs` (screen scan), `update.rs`, `instance.rs` (one copy at a time), and `location.rs` (the data folder and settings). |
| [ui/](ui/) | The Slint interface: `app.slint` (the window, its pages and dialogs), `account-card.slint`, `navigation.slint`, `service-icons.slint`, `title-bar.slint` (the window's own title bar), `about.slint`, `widgets.slint` and `theme.slint`. |
| [assets/](assets/) | The app icon, the Windows manifest, the [service icons](assets/icons/README.md), the README images with the [program that renders the screenshots](assets/screenshots/render.rs), [sample vaults](assets/tests/) for the tests, and [how to make a release](assets/releases.md). |
