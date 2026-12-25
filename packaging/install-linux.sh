#!/usr/bin/env bash
# Install from a Linux release or pass the extracted directory to the source copy.
set -euo pipefail
if (( $# > 1 )); then
    echo "Usage: $0 [extracted-release-directory]" >&2
    exit 2
fi
here=$(cd "$(dirname "$0")" && pwd)
src=$(cd -- "${1:-$here}" && pwd)
icon="$src/metanoia.png"
# Releases such as 2026.12.01 predate the bundled installer and icon.
if [[ $# == 1 && ! -f "$icon" ]]; then icon="$here/../assets/metanoia.png"; fi
data=${XDG_DATA_HOME:-"$HOME/.local/share"}
bin="$HOME/.local/bin"
root="$HOME/.local/opt/metanoia"
icons="$data/icons/hicolor/256x256/apps"
apps="$data/applications"
if [[ ! -f "$src/metanoia" || ! -x "$src/metanoia" ||
      ! -f "$src/metanoia-tts" || ! -x "$src/metanoia-tts" ||
      ! -f "$src/content/core.db" || ! -f "$icon" ]]; then
    echo "Expected an extracted Metanoia Linux release with both executables, content/core.db and an icon." >&2
    exit 1
fi
mkdir -p "$root"
# Serialize concurrent installs so both see the same current/ tree.
exec 9>"$root/.install.lock"
flock 9
for link in "$bin/metanoia" "$bin/metanoia-tts" "$root/current"; do
    if [[ -e "$link" && ! -L "$link" ]]; then
        echo "Refusing to replace $link. Move it aside first." >&2
        exit 1
    fi
done
mkdir -p "$bin" "$apps" "$icons"
mkdir -p -m 700 "$data/Metanoia"
stage=$(mktemp -d "$root/.install.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
cat > "$stage/metanoia.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Metanoia
Comment=Read and study the Bible
Exec="$bin/metanoia"
Icon=$icons/metanoia.png
StartupWMClass=Metanoia
Terminal=false
Categories=Education;Literature;
Keywords=Bible;Greek;Study;
DESKTOP
if command -v desktop-file-validate >/dev/null; then
    desktop-file-validate "$stage/metanoia.desktop"
fi
# Preserve old releases on upgrades. Identical reinstalls only refresh launcher files.
active="$root/current"
if [[ -x "$active/metanoia" && -x "$active/metanoia-tts" ]] &&
    cmp -s "$src/metanoia" "$active/metanoia" &&
    cmp -s "$src/metanoia-tts" "$active/metanoia-tts" &&
    diff -qr "$src/content" "$active/content" >/dev/null; then
    echo "The installed program and content are up to date."
else
    mkdir "$stage/build"
    install -m755 "$src/metanoia" "$src/metanoia-tts" "$stage/build/"
    cp -R "$src/content" "$stage/build/"
    dest="$root/build-${stage##*.}"
    mv -T "$stage/build" "$dest"
    ln -s "$dest" "$stage/current"
    mv -Tf "$stage/current" "$active"
fi
for program in metanoia metanoia-tts; do
    ln -sfnT "$active/$program" "$bin/$program"
done
install -m644 "$icon" "$icons/metanoia.png"
install -m644 "$stage/metanoia.desktop" "$apps/metanoia.desktop"
if command -v update-desktop-database >/dev/null; then
    update-desktop-database "$apps"
fi
echo "Open Metanoia in your launcher or run $bin/metanoia."
