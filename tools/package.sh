#!/bin/sh
# Builds the Linux release files into dist/:
#   hamzaban_amd64.deb             Debian, Ubuntu, Mint (needs dpkg-deb)
#   hamzaban-linux-x86_64.tar.gz   any distribution, with install.sh
#   SHA256SUMS-linux.txt           checksums
#
#   rustup target add x86_64-unknown-linux-musl
#   sh tools/package.sh
#
# Set HAMZABAN_BIN to package an existing binary instead of building one.
set -eu
cd "$(dirname "$0")/.."

# Cargo.toml is the only place where the version is written.
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
target=x86_64-unknown-linux-musl
if [ -z "${HAMZABAN_BIN:-}" ]; then
    cargo build --release --locked --target "$target"
    HAMZABAN_BIN=target/$target/release/hamzaban
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p dist

icon() { # size -> file
    if [ "$1" = 256 ]; then echo assets/hamzaban.png; else echo "assets/linux/hamzaban-$1.png"; fi
}

# ---- .deb ----
deb=$work/deb
install -Dm755 "$HAMZABAN_BIN" "$deb/usr/bin/hamzaban"
install -Dm644 installer/linux/hamzaban.desktop "$deb/usr/share/applications/hamzaban.desktop"
for size in 48 128 256; do
    install -Dm644 "$(icon $size)" "$deb/usr/share/icons/hicolor/${size}x$size/apps/hamzaban.png"
done
install -Dm644 LICENSE "$deb/usr/share/doc/hamzaban/copyright"
mkdir -p "$deb/DEBIAN"
cat > "$deb/DEBIAN/control" <<CONTROL
Package: hamzaban
Version: $version
Architecture: amd64
Maintainer: HB2102 <125037978+HB2102@users.noreply.github.com>
Installed-Size: $(du -sk "$deb/usr" | cut -f1)
Depends: curl
Recommends: libnotify-bin, xdg-utils, zenity | kdialog, fontconfig
Suggests: wl-clipboard, fonts-vazirmatn
Section: utils
Priority: optional
Homepage: https://github.com/HB2102/Hamzaban
Description: Translate selected text with a hotkey (Persian and English)
 Select text in any program and press Ctrl+Alt+E: a small popup shows the
 translation, Persian to English or English to Persian. Free services work
 without an account; DeepL, Google Cloud, Microsoft and AI services can be
 added with your own key. Works on X11 and Wayland (GNOME, KDE and others).
CONTROL
chmod 755 "$deb/DEBIAN"
dpkg-deb --root-owner-group -Zxz --build "$deb" dist/hamzaban_amd64.deb >/dev/null

# ---- .tar.gz ----
tar_dir=$work/hamzaban
mkdir -p "$tar_dir/icons"
install -m755 "$HAMZABAN_BIN" "$tar_dir/hamzaban"
install -m755 installer/linux/install.sh "$tar_dir/install.sh"
install -m644 installer/linux/hamzaban.desktop LICENSE "$tar_dir/"
for size in 48 128 256; do
    install -m644 "$(icon $size)" "$tar_dir/icons/hamzaban-$size.png"
done
tar -C "$work" --owner=0 --group=0 --numeric-owner -czf dist/hamzaban-linux-x86_64.tar.gz hamzaban

cd dist
sha256sum hamzaban_amd64.deb hamzaban-linux-x86_64.tar.gz > SHA256SUMS-linux.txt
echo "Hamzaban $version"
ls -l hamzaban_amd64.deb hamzaban-linux-x86_64.tar.gz
