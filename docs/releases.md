# Release Portable Authenticator

Releases are automatic. When a commit reaches `main` and the version in `Cargo.toml` has no tag yet, the [Build release workflow](../.github/workflows/release.yml) does the following:

1. Checks formatting, runs Clippy and the tests.
2. Builds every platform. Each build job lists its file sizes in the run summary.
3. Creates the tag, such as `v1.1.0`, on that commit and publishes the [GitHub release](https://github.com/jmazyar/portable-authenticator/releases) with the files and a SHA-256 manifest.

Other pushes to `main` run only the checks, because their version is already released. Changes to Markdown files and `docs/` don't start the workflow at all. If any check or build fails, nothing is tagged or published. Fix the problem and push again.

The release page text comes from [release-notes.sh](../.github/scripts/release-notes.sh): a short introduction, a downloads table with sizes, and getting-started steps, followed by GitHub's list of changes. Edit that script to change the wording. To preview it, run it with a tag, the repository, and a folder of files: `.github/scripts/release-notes.sh v1.0.0 jmazyar/portable-authenticator dist`.

## Cut a release

1. Set `version` in `Cargo.toml`, such as `1.1.0`.
2. Run `docker compose run --rm shell cargo check` to update `Cargo.lock`, then `docker compose run --rm check` to run the checks.
3. If the UI changed, run `docker compose run --rm screenshots`.
4. Commit and push to `main`, or merge a branch into it. The release appears on the Releases page when the workflow finishes.

## Other ways to run it

- **Test builds without releasing:** in the **Actions** tab, run **Build release** on any branch other than `main`. It builds every platform and keeps the files as workflow artifacts. Run on `main`, it also releases if the version is new.
- **Release from a tag:** pushing a tag such as `v1.1.0` still works. The tag must match the version in `Cargo.toml`.
- **Review before publishing:** create a draft release for the tag by hand first. The workflow uploads the files to that draft and publishes it.

## Platform downloads

| Target | File | Notes |
| --- | --- | --- |
| Windows x64 | `portable-authenticator-windows-x64.exe` | Single executable with the C runtime linked in. Keeps its vault beside it. |
| Windows ARM64 | `portable-authenticator-windows-arm64.exe` | As above, for ARM devices. |
| Linux x64 and ARM64 | `portable-authenticator-linux-<arch>.tar.gz` | One executable, built on Ubuntu 22.04 for compatibility with older distributions. Needs Fontconfig and FreeType at runtime. |
| macOS Intel and Apple silicon | `portable-authenticator-macos-universal.zip` | Universal `.app`, ad-hoc signed. Developer ID signing and notarization are separate from this workflow. |

## Signing

The Windows executable is unsigned, so SmartScreen may warn on first launch until the file builds reputation. To sign it, add a signing step after the Windows build with your certificate, for example with `signtool sign /fd SHA256 /tr <timestamp-url> /td SHA256`, before the upload step.

For macOS, replace the ad-hoc `codesign --sign -` step with your Developer ID identity, then notarize the ZIP with `xcrun notarytool submit` and staple the ticket.
