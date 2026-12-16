#!/usr/bin/env bash
# Writes the release page text for a tag: an introduction and a downloads table.
# Usage: release-notes.sh <tag> <repository> <dist-folder>
set -euo pipefail

tag=$1
repository=$2
dist=$3
base="https://github.com/$repository/releases/download/$tag"

size() {
  awk -v bytes="$(wc -c < "$1")" 'BEGIN { printf "%.1f MB", bytes / 1048576 }'
}

row() {
  local platform=$1 file=$2 notes=$3
  if [[ -f "$dist/$file" ]]; then
    echo "| $platform | [$file]($base/$file) | $(size "$dist/$file") | $notes |"
  fi
}

cat <<EOF
Portable Authenticator keeps your two-factor codes offline in an encrypted vault. Each download is a single file with no installer. The encrypted vault and settings are kept in a **Portable Authenticator Data** folder beside the app, so you can carry both on a USB drive or keep them in any folder you choose.

## Downloads

| Platform | File | Size | Notes |
| --- | --- | --- | --- |
EOF
row "Windows 10 and 11 (x64)" portable-authenticator-windows-x64.exe "Most Windows PCs."
row "Windows 11 on ARM" portable-authenticator-windows-arm64.exe "Surface Pro X and other ARM devices."
row "Linux (x64)" portable-authenticator-linux-x64.tar.gz "Needs Fontconfig and FreeType, included in desktop distributions."
row "Linux (ARM64)" portable-authenticator-linux-arm64.tar.gz "Raspberry Pi 4 and later, ARM laptops."
row "macOS 11 and later" portable-authenticator-macos-universal.zip "Universal app for Apple silicon and Intel Macs."

cat <<EOF

[SHA256SUMS.txt]($base/SHA256SUMS.txt) lists a checksum for each file.

## Getting started

1. Put the file in a folder you can write to, such as a USB drive or Documents. On Linux, extract the archive. On macOS, unzip it and move the app out of Downloads.
2. Open it. Windows may show a SmartScreen warning because the file is new and unsigned: choose **More info**, then **Run anyway**. On macOS, Control-click the app and choose **Open** the first time.
3. Create a vault with a password, or continue without one, and add accounts with a setup key, link, or QR image.

Keep a copy of your vault password. It is needed to open the vault and its backups.
EOF
