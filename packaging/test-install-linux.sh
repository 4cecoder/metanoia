#!/usr/bin/env bash
# Run only in throwaway homes. The optional argument tests a real extracted release.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export HOME="$tmp/test user" XDG_DATA_HOME="$tmp/user data"
bundle="$tmp/Metanoia-test"
bin="$HOME/.local/bin"
root="$HOME/.local/opt/metanoia"
desktop="$XDG_DATA_HOME/applications/metanoia.desktop"
icon="$XDG_DATA_HOME/icons/hicolor/256x256/apps/metanoia.png"
mkdir -p "$bundle/content"
for file in metanoia metanoia-tts; do
    printf '#!/bin/sh\nexit 0\n' > "$bundle/$file"
    chmod +x "$bundle/$file"
done
echo old > "$bundle/content/core.db"
cp "$here/../assets/metanoia.png" "$bundle/metanoia.png"
cp "$here/install-linux.sh" "$bundle/"
"$bundle/install-linux.sh"
first=$(readlink -f "$root/current")
[[ -d "$XDG_DATA_HOME/Metanoia" ]]
echo keep > "$XDG_DATA_HOME/Metanoia/user.db"
grep -Fx "Exec=\"$bin/metanoia\"" "$desktop"
grep -Fx "Icon=$icon" "$desktop"
if command -v desktop-file-validate >/dev/null; then desktop-file-validate "$desktop"; fi
# Reinstalling identical payload must repair launcher files without duplicating content.
rm "$bin/metanoia-tts" "$desktop" "$icon"
"$bundle/install-linux.sh"
[[ $(readlink -f "$root/current") == "$first" ]]
[[ -f "$desktop" && -f "$icon" ]]
"$bin/metanoia"
"$bin/metanoia-tts"
# Content-only and binary-only upgrades must both switch the active tree.
echo new > "$bundle/content/core.db"
"$bundle/install-linux.sh"
second=$(readlink -f "$root/current")
[[ "$second" != "$first" && $(cat "$first/content/core.db") == old ]]
[[ $(cat "$second/content/core.db") == new ]]
echo '# new worker' >> "$bundle/metanoia-tts"
"$bundle/install-linux.sh"
third=$(readlink -f "$root/current")
[[ "$third" != "$second" ]]
cmp "$bin/metanoia-tts" "$bundle/metanoia-tts"
rm "$bundle/content/core.db"
if "$bundle/install-linux.sh"; then exit 1; fi
[[ $(readlink -f "$root/current") == "$third" ]]
[[ $(cat "$XDG_DATA_HOME/Metanoia/user.db") == keep ]]
# Older tarballs lack both the installer and icon. Support installation from source.
rm "$bundle/install-linux.sh" "$bundle/metanoia.png"
echo old > "$bundle/content/core.db"
export HOME="$tmp/old release"
unset XDG_DATA_HOME
mkdir -p "$HOME/.local/bin"
echo local > "$HOME/.local/bin/metanoia"
if "$here/install-linux.sh" "$bundle"; then exit 1; fi
[[ $(cat "$HOME/.local/bin/metanoia") == local ]]
rm "$HOME/.local/bin/metanoia"
"$here/install-linux.sh" "$bundle"
[[ -f "$HOME/.local/share/applications/metanoia.desktop" ]]
cmp "$here/../assets/metanoia.png" "$HOME/.local/share/icons/hicolor/256x256/apps/metanoia.png"
if [[ $# == 1 ]]; then
    export HOME="$tmp/real bundle"
    if [[ -x "$1/install-linux.sh" ]]; then
        "$1/install-linux.sh"
    else
        "$here/install-linux.sh" "$1"
    fi
    cmp "$1/metanoia" "$HOME/.local/bin/metanoia"
    cmp "$1/metanoia-tts" "$HOME/.local/bin/metanoia-tts"
    diff -qr "$1/content" "$HOME/.local/opt/metanoia/current/content"
fi
