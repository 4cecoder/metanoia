# Linux installation

[Downloads](../README.md#download-metanoia) · [All documentation](index.md)

## Read from the 2026.12.01 archive

Download the [Linux x64 archive](https://github.com/4cecoder/metanoia/releases/download/2026.12.01/Metanoia-2026.12.01-linux-x64.tar.gz) and extract it. Keep the two programs and the `content` folder together. The published archive has no installer. Its reader expects a data folder to exist on first launch.

Open a terminal **inside the extracted folder** and run

```bash
mkdir -p -m 700 "${XDG_DATA_HOME:-$HOME/.local/share}/Metanoia"
./metanoia
```

That first command fixes the “unable to open database file” error on a fresh profile. It leaves existing notes alone. If the error persists, check the folder belongs to your account and is writable. For repeat visits, open `metanoia` in the same extracted folder or install a launcher below.

## Gentoo Linux installation (x86-64, glibc)

Use your regular account on a Wayland or X11 desktop with working graphics drivers and ALSA (`media-libs/alsa-lib`). The installer uses Bash, GNU coreutils, diffutils and `flock` from util-linux. If installed, `dev-util/desktop-file-utils` validates the launcher and refreshes the application database. Installation stays in your home directory and makes no Portage changes.

### Existing 2026.12.01 release

The [2026.12.01 Linux archive](https://github.com/4cecoder/metanoia/releases/tag/2026.12.01) includes the reader, speech worker and content. For this older archive, run the installer from a checkout containing `packaging/install-linux.sh` and `assets/metanoia.png`. Start in the checkout root.

```bash
(
  set -e
  work=$(mktemp -d)
  archive=Metanoia-2026.12.01-linux-x64.tar.gz
  curl -fL "https://github.com/4cecoder/metanoia/releases/download/2026.12.01/$archive" -o "$work/$archive"
  echo "c9e1227611cf897011e09479030d9c76e35e6df8255cdd938b477325983fe7f6  $work/$archive" | sha256sum -c -
  tar -xzf "$work/$archive" -C "$work"
  packaging/install-linux.sh "$work/Metanoia-2026.12.01-linux-x64"
  echo "You can now remove $work"
)
```

### Releases with the bundled installer

Download the Linux x64 archive and matching `SHA256SUMS` from the same [release](https://github.com/4cecoder/metanoia/releases). In a fresh folder containing just those two downloads, run

```bash
(
  set -e
  sha256sum --check --ignore-missing SHA256SUMS
  tar -xzf Metanoia-*-linux-x64.tar.gz
  ./Metanoia-*-linux-x64/install-linux.sh
)
```

Open **Metanoia** in the application launcher or run `~/.local/bin/metanoia`. The installer creates links for `metanoia` and `metanoia-tts` in `~/.local/bin`. It switches `~/.local/opt/metanoia/current` to the new program and bundled content on upgrades. Previous builds remain available. Running the same installer again repairs launcher files without creating another copy of an unchanged build.

Your notes and settings stay under `${XDG_DATA_HOME:-$HOME/.local/share}/Metanoia`. If the launcher entry is missing, check `${XDG_DATA_HOME:-$HOME/.local/share}/applications/metanoia.desktop`. Restart a launcher that caches its application list.
