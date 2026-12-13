# Portable Authenticator

A Flutter desktop and mobile app for managing one-time passwords offline. It supports TOTP and HOTP with SHA-1, SHA-256, or SHA-512 and six to nine digits.

![Portable Authenticator showing an account card and live countdown](docs/authenticator.png)

## Run locally

Install Flutter 3.50 or later and the desktop build tools for your platform. Then run:

```sh
flutter pub get
flutter run -d linux
flutter analyze
flutter test
```

Use `-d windows` or `-d macos` on those platforms. For Android and iOS, start an emulator or simulator, or connect a device, then select it with `flutter devices` and `flutter run -d <device>`. iOS builds require Xcode.

## Working with the vault

- **Add account** accepts a Base32 key, an `otpauth://` link, or a QR image. It also reads Google Authenticator transfer links and QR images. Import each QR image in a multi-image transfer.
- **Vault settings → Import setup links** reads a text file with one setup link per line. Blank lines and lines beginning with `#` are ignored.
- Time-based codes refresh automatically. The counter-based copy button generates the next code and commits the incremented counter before putting the code on the clipboard.
- Use the account menu to rename, reorder, star, or remove accounts. Search matches account names and issuers.
- The vault is encrypted with AES-256-GCM and a password-derived key using PBKDF2-HMAC-SHA256. Keep a copy of the password. It is required to reopen the vault and its encrypted backups.
- To skip the password, choose **Continue without password** when creating the vault. The vault then opens automatically, and so do backups you save from it. Anyone with access to the device or the vault file can read your codes. Use **Vault settings → Set vault password** to add a password later, or **Remove vault password** to go back to no password.

The vault lives in the platform's application support directory by default. **Vault settings** shows the file path. On desktop, **Choose vault folder** on the lock screen opens or creates `authenticator.vault` in the selected folder. On desktop and mobile, **Vault settings → Import encrypted backup** merges a backup into the current vault after you enter the backup password.

On Windows, extract the portable release ZIP to a writable folder and double-click `portable_authenticator.exe`. The app uses `authenticator.vault` beside the executable. Close the app before moving the folder, and keep the DLLs, `data` folder, and `portable.mode` file with it.

On Windows and Linux, you can also pass a writable vault path as the executable's first argument:

```sh
./portable_authenticator /path/to/authenticator.vault
```

When moving a vault, close the app first and copy the `.vault` file. The lock and temporary files are local to the running app.

## Moving from the Windows version

Export your accounts as a plain text setup-link file in the Windows app, then import it in **Vault settings**. After checking that the new vault contains your accounts, remove the plaintext transfer file. Legacy `.config`, password-protected ZIP and PGP exports require conversion through the old app. Windows-specific features such as the system tray and DPAPI protection were retired in this rewrite.

## GitHub Releases

Push a tag matching the version in `pubspec.yaml` to build a draft on the project's [Releases page](https://github.com/jmazyar/portable-authenticator/releases). Review the assets and publish the draft from GitHub. See [release and signing instructions](docs/releases.md) for versioning, platform downloads, and signing setup.
