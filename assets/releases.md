# Release Portable Authenticator

The [Build/Release workflow](../.github/workflows/release.yml) builds the downloads and publishes them on the Releases page. It also runs the checks and updates the README screenshots when selected. You start every release by hand from the **Actions** tab. Nothing builds or publishes on push.

## Make a release

1. Push the commit you want to release. If the UI changed, tick **Update README screenshots** in this run or in a **Checks only** run before it.
2. On GitHub, open **Actions → Build/Release → Run workflow**.
3. Fill in the form:

   | Field | What it does |
   | --- | --- |
   | Use workflow from | The branch to build, usually `main`. |
   | Tag | For example `v0.1` or `v1.1.0`. Required to publish. Missing numbers count as zero: `v0.1` builds as version 0.1.0, while the tag and release keep the name `v0.1`. A suffix such as `v1.1.0-beta.1` marks the release as a pre-release. With **Build only** it can stay empty. |
   | What to do | **Publish release** tags the commit and publishes the release right away. **Build only** keeps the files as workflow artifacts and creates no tag or release. **Checks only** builds nothing and runs only the checks and screenshots selected. |
   | Run checks | Formatting, Clippy for the Linux and Windows code, and the tests. With **Publish release**, nothing is published unless they pass. |
   | Update README screenshots | Renders the images the README shows, runs the checks, and once they pass commits the images to `assets/screenshots/` on the branch, in the name of whoever started the run. Pull afterwards. |
   | Other screens | Screens to render for a look, such as `cards-small min-settings`, attached to the run as `screens` and not committed. The names are the `shot(...)` calls in [render.rs](screenshots/render.rs). |
   | Platform checkboxes | The builds to include. The downloads table lists only the files that were built. |

4. Click **Run workflow**. The run builds the selected platforms. Each build lists its file sizes in the run summary. Last, it tags the commit and creates the release.

The tag is the only place the version is set: `Cargo.toml` has none. The workflow writes the tag's version into `Cargo.toml` and `Cargo.lock` for that build only. Builds without a tag, local ones included, report version 0.0.0 and show **Development build** at the bottom of Vault settings. A release build shows **Version 1.1.0** there instead.

The run summary ends with **Published** and the release link. The workflow never leaves drafts: it fails the run if GitHub didn't make the release public.

The latest published release appears in the **Releases** box on the repository's home page. If that box is missing, click the gear next to **About** on the home page and tick **Releases** under "Include in the home page".

If a build fails, nothing is tagged or released. Tick **Run checks** to have the release wait for formatting, Clippy, and the tests to pass. A tag whose release is already published is refused, and so is an existing tag on a different commit, so choose a new tag. These are checked before anything is built.

The release page text comes from [release-notes.sh](../.github/scripts/release-notes.sh): a short introduction, a downloads table with sizes, and getting-started steps. GitHub's generated "What's Changed" list and "Full Changelog" link are left out. Edit that script to change the wording. To preview it, run it with a tag, the repository, and a folder of files: `.github/scripts/release-notes.sh v1.0.0 jmazyar/portable-authenticator dist`.

## Platform downloads

| Target | File | Notes |
| --- | --- | --- |
| Windows x64 | `portable-authenticator-windows-x64.exe` | Single executable with the C runtime linked in. Keeps its vault beside it. |
| Windows ARM64 | `portable-authenticator-windows-arm64.exe` | As above, for ARM devices. |
| Linux x64 and ARM64 | `portable-authenticator-linux-<arch>.tar.gz` | One executable, built on Ubuntu 22.04 for compatibility with older distributions. Needs Fontconfig and FreeType at runtime. |
| macOS Intel and Apple silicon | `portable-authenticator-macos-universal.zip` | Universal `.app`, ad-hoc signed. Developer ID signing and notarization are separate from this workflow. |

The app's updater looks for these exact file names, and for `SHA256SUMS.txt`, in the latest published release, so keep them unchanged. It ignores prereleases, because GitHub's "latest release" never points at one. A build with an older version than the latest release offers to update to it.

## Signing

The Windows executable is unsigned, so SmartScreen may warn on first launch until the file builds reputation. To sign it, add a signing step after the Windows build with your certificate, for example with `signtool sign /fd SHA256 /tr <timestamp-url> /td SHA256`, before the upload step.

For macOS, replace the ad-hoc `codesign --sign -` step with your Developer ID identity, then notarize the ZIP with `xcrun notarytool submit` and staple the ticket.
