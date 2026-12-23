#!/bin/bash
# Cross-builds cloudkey-media for arm64 and packs it as a Debian package.
#
#   tools/build-deb.sh WORK_DIR
#
# Needs no root, only: Debian 13 on amd64, gcc-aarch64-linux-gnu, pkg-config, curl, Rust with the target
# aarch64-unknown-linux-gnu. The arm64 libraries are unpacked to WORK_DIR/sysroot; an existing one is used again.
set -euo pipefail

[ $# = 1 ] || { sed -n '4p' "$0"; exit 1; }
mkdir -p "$1"
WORK=$(realpath "$1")
SRC=$(realpath "$(dirname "$0")/..")
SYSROOT=$WORK/sysroot
LIB=$SYSROOT/usr/lib/aarch64-linux-gnu
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$SRC/Cargo.toml" | head -1)

fetch_sysroot() {
	local a=$WORK/apt
	rm -rf "$a" "$SYSROOT.part"
	mkdir -p "$a"/{state/lists/partial,cache/archives/partial} "$SYSROOT.part"
	: > "$a/status"
	echo "deb [signed-by=/usr/share/keyrings/debian-archive-keyring.gpg] https://deb.debian.org/debian trixie main" > "$a/sources.list"
	local opts=(-o "Dir::State=$a/state" -o "Dir::State::status=$a/status" -o "Dir::Cache=$a/cache"
		-o "Dir::Etc::sourcelist=$a/sources.list" -o Dir::Etc::sourceparts=/dev/null -o Debug::NoLocking=1
		-o APT::Architecture=arm64 -o APT::Architectures=arm64 -o Acquire::Languages=none)
	apt-get "${opts[@]}" update
	apt-get "${opts[@]}" install -y --no-install-recommends --download-only \
		libgbm-dev libudev-dev libinput-dev libxkbcommon-dev libseat-dev libfontconfig-dev
	for deb in "$a"/cache/archives/*.deb; do
		dpkg-deb -x "$deb" "$SYSROOT.part"
	done
	mv "$SYSROOT.part" "$SYSROOT"
}

[ -d "$SYSROOT" ] || fetch_sysroot
# The C library comes with the cross compiler, so hide the one in the sysroot.
rm -f "$LIB"/lib{c,m}.so "$LIB"/*.a

export PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG_SYSROOT_DIR=$SYSROOT
export PKG_CONFIG_LIBDIR=$LIB/pkgconfig:$SYSROOT/usr/share/pkgconfig
export CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS="-C strip=symbols -C link-arg=-Wl,-rpath-link,$LIB -C link-arg=-Wl,--allow-shlib-undefined"
export CARGO_TARGET_DIR=$WORK/target
(cd "$SRC" && cargo build --release --locked --target aarch64-unknown-linux-gnu)

PKG=$WORK/pkg
rm -rf "$PKG"
install -Dm755 "$WORK/target/aarch64-unknown-linux-gnu/release/cloudkey-media" "$PKG/usr/bin/cloudkey-media"
install -Dm644 "$SRC/data/cloudkey-media@.service" "$PKG/usr/lib/systemd/system/cloudkey-media@.service"
install -Dm644 "$SRC/README.md" "$PKG/usr/share/doc/cloudkey-media/README.md"
install -Dm644 "$SRC/LICENSE" "$PKG/usr/share/doc/cloudkey-media/copyright"
mkdir -p "$PKG/DEBIAN"
# Recommended: what mpv from cloudkey-media-arm64.tar.gz needs.
cat > "$PKG/DEBIAN/control" <<EOF
Package: cloudkey-media
Version: $VERSION
Architecture: arm64
Maintainer: RayTrunk <186974450+RayTrunk@users.noreply.github.com>
Section: video
Priority: optional
Installed-Size: $(du -sk "$PKG/usr" | cut -f1)
Depends: libc6 (>= 2.41), libgcc-s1, alsa-utils, curl, ca-certificates, fonts-open-sans, libegl1, libgles2, libegl-mesa0, libgl1-mesa-dri, libfontconfig1, libfreetype6, libgbm1, libinput10, libseat1, libudev1, libxkbcommon0, seatd, xkb-data
Suggests: cog, gstreamer1.0-alsa, gstreamer1.0-gl, gstreamer1.0-plugins-bad, gstreamer1.0-plugins-good
Recommends: libasound2t64, libass9, libbz2-1.0, libdav1d7, libdisplay-info2, libdrm2, libgnutls30t64, liblua5.2-0, libplacebo349, zlib1g
Homepage: https://github.com/RayTrunk/cloudkey-media
Description: TV interface for Linux TV boxes
 Home screen with live TV, radio and weather, shown directly on the console.
 Playback uses mpv.
EOF
# systemd has to notice a new or changed unit.
printf '#!/bin/sh\n[ ! -d /run/systemd/system ] || systemctl daemon-reload\n' | tee "$PKG/DEBIAN/postinst" > "$PKG/DEBIAN/postrm"
chmod 755 "$PKG/DEBIAN/postinst" "$PKG/DEBIAN/postrm"
DEB=$WORK/cloudkey-media_${VERSION}_arm64.deb
dpkg-deb --root-owner-group --build "$PKG" "$DEB"
sha256sum "$DEB"
