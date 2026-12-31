# Linux installation

[Downloads](../README.md#download-metanoia) · [All documentation](index.md)

## Install on Linux

Use the [2026.12.31.6 x86-64 archive](https://github.com/4cecoder/metanoia/releases/download/2026.12.31.6/Metanoia-2026.12.31.6-linux-x64.tar.gz) on an Intel or AMD computer with glibc 2.35 or newer. Check with `getconf GNU_LIBC_VERSION`. This archive includes the offline library and installs under your home folder. It does not support Alpine’s musl or ARM devices.

The reader needs a graphical desktop, graphics drivers, ALSA and keyboard libraries. If it exits with a missing **libxkbcommon-x11** message, install the matching package below.

| Distribution | Keyboard package | Audio package |
| --- | --- | --- |
| Ubuntu 22.04 and Debian 12 | `libxkbcommon-x11-0` | `libasound2` |
| Fedora 45 | `libxkbcommon-x11` | `alsa-lib` |
| Gentoo | `x11-libs/libxkbcommon` with X11 support | `media-libs/alsa-lib` |

1. Save the [archive](https://github.com/4cecoder/metanoia/releases/download/2026.12.31.6/Metanoia-2026.12.31.6-linux-x64.tar.gz) and [SHA256SUMS](https://github.com/4cecoder/metanoia/releases/download/2026.12.31.6/SHA256SUMS) together in a new directory.
2. Open a terminal there and run the following as your regular user.
3. Start **Metanoia** from the application launcher or run `~/.local/bin/metanoia`.

```bash
(
  set -e
  grep -F '  Metanoia-2026.12.31.6-linux-x64.tar.gz' SHA256SUMS | sha256sum -c -
  tar -xzf Metanoia-2026.12.31.6-linux-x64.tar.gz
  ./Metanoia-2026.12.31.6-linux-x64/install-linux.sh
)
```

## Install on Gentoo

The [Gentoo 2026.12.25 release](https://github.com/4cecoder/metanoia/releases/tag/gentoo-2026.12.25) requires x86-64 and glibc 2.44 or newer. Check with `getconf GNU_LIBC_VERSION`. For glibc 2.35 through 2.43, use the [current Linux download](#install-on-linux). It includes the Bible text, reader, speech worker, icon and installer. You can start reading without downloading the optional speech models.

Use your regular account on a Wayland or X11 desktop with working graphics drivers and ALSA (`media-libs/alsa-lib`). The installer uses Bash, GNU coreutils, diffutils and `flock` from util-linux. If installed, `dev-util/desktop-file-utils` validates the launcher and refreshes the application database. No root privileges or Portage changes are needed.

1. Download the [Gentoo archive](https://github.com/4cecoder/metanoia/releases/download/gentoo-2026.12.25/Metanoia-2026.12.25-linux-x64.tar.gz) and [SHA256SUMS](https://github.com/4cecoder/metanoia/releases/download/gentoo-2026.12.25/SHA256SUMS) into a new folder.
2. Open a terminal in that folder. Run the commands below. They stop if verification fails.
3. Open **Metanoia** in your launcher or run `~/.local/bin/metanoia`.

```bash
(
  set -e
  sha256sum --check SHA256SUMS
  tar -xzf Metanoia-2026.12.25-linux-x64.tar.gz
  ./Metanoia-2026.12.25-linux-x64/install-linux.sh
)
```

### Upgrading or repairing the launcher

Close the reader before upgrading. Running the installer again refreshes the launcher without duplicating an unchanged build. It links `metanoia` and `metanoia-tts` into `~/.local/bin` and points `~/.local/opt/metanoia/current` to the active build. Previous builds remain available.

Your notes and settings stay under `${XDG_DATA_HOME:-$HOME/.local/share}/Metanoia`. If the launcher entry is missing, look for `${XDG_DATA_HOME:-$HOME/.local/share}/applications/metanoia.desktop` and restart any launcher that caches its application list.

## Listen on Gentoo

Open **Voice → Narrate** and choose **Install speech models (884 MB)**. The size reflects what remains to download. If the files are already present, the button disappears. Once setup finishes, choose a narrator under **Voice → Narrators**, return to **Narrate** and select **Test voice**. In the reader, right-click a verse and choose **Play from here**.

### Add optional voices

Open **Voice → Voice packs** or **Settings → Download voice packs**. Choose **Download & install** on a pack, then select a voice under **Narrators**. The packs add choices to your library. They still need the speech models above.

### Record your own voice

1. Choose **Voice → Clone a voice**. Record 10–20 seconds in a quiet room or import a clear WAV. Use your own voice or a recording you have permission to use.
2. Trim away silence and background noise. Type exactly what you hear in the trimmed clip, or choose **Auto-transcribe** and correct the result. Transcript checking can require a separate speech recognition download.
3. Give the voice a name and choose **Save voice**. Select it in **Narrators** and try **Test voice**. If it stumbles on words, check that the transcript matches the trimmed recording.

## Older Linux archive

The 2026.12.01 Linux build predates the Gentoo installer, voice-pack controls and speech setup button. Installing a launcher for that build leaves its feature set unchanged.


Download the [Linux x64 archive](https://github.com/4cecoder/metanoia/releases/download/2026.12.01/Metanoia-2026.12.01-linux-x64.tar.gz) and extract it. Keep the two programs and the `content` folder together. The published archive has no installer. Its reader expects a data folder to exist on first launch.

Open a terminal **inside the extracted folder** and run

```bash
mkdir -p -m 700 "${XDG_DATA_HOME:-$HOME/.local/share}/Metanoia"
./metanoia
```

That first command fixes the “unable to open database file” error on a fresh profile. It leaves existing notes alone. If the error persists, check the folder belongs to your account and is writable. For repeat visits, open `metanoia` in the same extracted folder or install a launcher below.

### Add a launcher to 2026.12.01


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
