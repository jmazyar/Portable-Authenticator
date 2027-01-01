# Release Portable Authenticator

The [Build/Release workflow](../.github/workflows/release.yml) builds the downloads and publishes them on the Releases page. You start it by hand from the **Actions** tab. Nothing builds or publishes on push.

There is only one release, with the tag `latest`. Each run replaces it, so there are no version numbers to choose, and the download links never change.

## Make a release

1. Push the commit you want to release.
2. On GitHub, open **Actions → Build/Release → Run workflow**.
3. Fill in the form:

   | Field | What it does |
   | --- | --- |
   | Use workflow from | The branch to build, usually `main`. |
   | Windows, Linux, macOS | The platforms to build. Leave all of them ticked for a release: a platform that isn't built has no download until the next one. With none ticked, the run only does the checks. |
   | Update the README screenshots | Renders the images the README shows, and commits them to `assets/screenshots/` on the branch once the checks pass, in the name of whoever started the run. Pull afterwards. |
   | Other screens | Screens to render for a look, such as `cards-small min-settings`, attached to the run as `screens` and not committed. The names are the `shot(...)` calls in [render.rs](screenshots/render.rs). |

4. Click **Run workflow**.

Clippy for the Linux and Windows code and the tests always run. If one of them or a build fails, nothing is published and the release before stays. The files are uploaded to a draft first, which then takes the place of the release, so the downloads are missing only for a moment. The run summary ends with **Published** and the link. Code that isn't formatted is only noted, and the formatted files are attached to the run as `formatted-source`.

Don't change files in `.github/workflows/` on the default branch while a release builds. GitHub refuses to tag the older commit then, and the run says to start again.

The text of the release page comes from [release-notes.sh](../.github/scripts/release-notes.sh). To preview it, run it with the repository and a folder of files: `.github/scripts/release-notes.sh jmazyar/portable-authenticator dist`.

## How the app finds updates

Every release has a small file, `build.txt`, with the number of the workflow run and the checksum of each download. The run's number is also built into the app, which offers to update when the one in `build.txt` is higher. The app never shows it. Builds made elsewhere have no number and never update.

The run number belongs to the workflow file. If `release.yml` is ever renamed, GitHub starts counting at 1 again, and apps that are already installed stop finding updates.

## Platform downloads

| Target | File | Notes |
| --- | --- | --- |
| Windows x64 | `portable-authenticator-windows-x64.exe` | Single executable with the C runtime linked in. Keeps its vault beside it. |
| Windows ARM64 | `portable-authenticator-windows-arm64.exe` | As above, for ARM devices. |
| Linux x64 and ARM64 | `portable-authenticator-linux-<arch>.tar.gz` | One executable, built on Ubuntu 22.04 for compatibility with older distributions. Needs Fontconfig and FreeType at runtime. |
| macOS Intel and Apple silicon | `portable-authenticator-macos-universal.zip` | Universal `.app`, ad-hoc signed. Developer ID signing and notarization are separate from this workflow. |

The app's updater looks for these exact file names, so keep them unchanged.

## Signing

The Windows executable is unsigned, so SmartScreen may warn on first launch until the file builds reputation. To sign it, add a signing step after the Windows build with your certificate, for example with `signtool sign /fd SHA256 /tr <timestamp-url> /td SHA256`, before the upload step.

For macOS, replace the ad-hoc `codesign --sign -` step with your Developer ID identity, then notarize the ZIP with `xcrun notarytool submit` and staple the ticket.
