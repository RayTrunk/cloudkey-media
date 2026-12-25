#!/bin/bash
# Cross-builds cloudkey-media for arm64 and packs it as a Debian package.
#
#   tools/build-deb.sh WORK_DIR
#
# Needs no root, only: Debian 13 on amd64, gcc-aarch64-linux-gnu, patch, pkg-config, curl, Rust with the target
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
		libgbm-dev libudev-dev libinput-dev libxkbcommon-dev libseat-dev libfontconfig-dev \
		libgstreamer-plugins-base1.0-dev libgudev-1.0-dev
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
# Panic messages contain the paths of the sources; do not publish those of the build machine.
REMAP="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$WORK=/build --remap-path-prefix=$SRC=/src"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS="$REMAP -C strip=symbols -C link-arg=-Wl,-rpath-link,$LIB -C link-arg=-Wl,--allow-shlib-undefined"
export CARGO_TARGET_DIR=$WORK/target
(cd "$SRC" && cargo build --release --locked --target aarch64-unknown-linux-gnu)

# The V4L2 plugin of GStreamer with a fix, only used for YouTube.
build_gst_plugin() {
	local v=1.26.2 tar=$WORK/gst-plugins-good.tar.xz src=$WORK/gst-plugins-good
	[ -f "$tar" ] || curl -fsSL -o "$tar" "https://deb.debian.org/debian/pool/main/g/gst-plugins-good1.0/gst-plugins-good1.0_$v.orig.tar.xz"
	echo "d864b9aec28c3a80895468c909dd303e5f22f92d6e2b1137f80e2a1454584339  $tar" | sha256sum -c --quiet -
	rm -rf "$src" && mkdir "$src" && tar -xf "$tar" -C "$src" --strip-components=1
	local p
	for p in "$SRC"/patches/gstreamer/*.patch; do patch -s -p1 -d "$src" < "$p"; done
	cd "$src/sys/v4l2"
	cat > config.h <<-EOF
		#define VERSION "$v"
		#define PACKAGE "gst-plugins-good"
		#define PACKAGE_VERSION VERSION
		#define GETTEXT_PACKAGE "gst-plugins-good-1.0"
		#define GST_LICENSE "LGPL"
		#define GST_PACKAGE_NAME "GStreamer Good Plugins, changed for cloudkey-media"
		#define GST_PACKAGE_ORIGIN "https://github.com/RayTrunk/cloudkey-media"
		#define LOCALEDIR "/usr/share/locale"
		#define GST_V4L2_ENABLE_PROBE 1
		#define HAVE_GUDEV 1
		#define HAVE_MMAP 1
		#define HAVE_UNISTD_H 1
	EOF
	local flags
	flags=$(pkg-config --cflags gstreamer-video-1.0 gstreamer-allocators-1.0 gudev-1.0)
	grep -oE "'[a-z0-9_-]+\.c'" meson.build | tr -d "'" | sort -u | while read -r c; do [ ! -f "$c" ] || echo "$c"; done |
		xargs -P "$(nproc)" -I{} sh -c "aarch64-linux-gnu-gcc -c -O2 -fPIC -w -DHAVE_CONFIG_H -I. -I../../gst-libs $flags {} -o {}.o"
	aarch64-linux-gnu-gcc -shared -s -o "$WORK/libgstvideo4linux2.so" ./*.c.o -L"$LIB" -Wl,-rpath-link,"$LIB" \
		-Wl,--allow-shlib-undefined -lgstallocators-1.0 -lgstvideo-1.0 -lgstbase-1.0 -lgstreamer-1.0 -lgudev-1.0 -lgobject-2.0 -lglib-2.0
}
(build_gst_plugin)

# The same for the decoders of Rockchip and Allwinner.
build_codecs_plugin() {
	local v=1.26.2 tar=$WORK/gst-plugins-bad.tar.xz src=$WORK/gst-plugins-bad
	[ -f "$tar" ] || curl -fsSL -o "$tar" "https://deb.debian.org/debian/pool/main/g/gst-plugins-bad1.0/gst-plugins-bad1.0_$v.orig.tar.xz"
	echo "cb116bfc3722c2de53838899006cafdb3c7c0bc69cd769b33c992a8421a9d844  $tar" | sha256sum -c --quiet -
	rm -rf "$src" && mkdir "$src" && tar -xf "$tar" -C "$src" --strip-components=1
	local p l
	for p in "$SRC"/patches/gstreamer-bad/*.patch; do patch -s -p1 -d "$src" < "$p"; done
	cd "$src/sys/v4l2codecs"
	cat > config.h <<-EOF
		#define VERSION "$v"
		#define PACKAGE "gst-plugins-bad"
		#define PACKAGE_VERSION VERSION
		#define GETTEXT_PACKAGE "gst-plugins-bad-1.0"
		#define GST_LICENSE "LGPL"
		#define GST_PACKAGE_NAME "GStreamer Bad Plug-ins, changed for cloudkey-media"
		#define GST_PACKAGE_ORIGIN "https://github.com/RayTrunk/cloudkey-media"
		#define HAVE_MAKEDEV_IN_SYSMACROS 1
	EOF
	# Two libraries are missing in the sysroot; their names are enough for linking.
	for l in codecs codecparsers; do
		echo | aarch64-linux-gnu-gcc -shared -nostdlib -Wl,-soname,libgst$l-1.0.so.0 -o libgst$l-1.0.so -x c -
	done
	local flags
	flags=$(pkg-config --cflags gstreamer-video-1.0 gstreamer-allocators-1.0 gstreamer-pbutils-1.0 gudev-1.0)
	printf '%s\n' *.c |
		xargs -P "$(nproc)" -I{} sh -c "aarch64-linux-gnu-gcc -c -O2 -fPIC -w -DHAVE_CONFIG_H -I. -I../../gst-libs $flags {} -o {}.o"
	aarch64-linux-gnu-gcc -shared -s -o "$WORK/libgstv4l2codecs.so" ./*.c.o -L. -L"$LIB" -Wl,-rpath-link,"$LIB" \
		-Wl,--allow-shlib-undefined -Wl,--no-as-needed -lgstcodecs-1.0 -lgstcodecparsers-1.0 -Wl,--as-needed \
		-lgstallocators-1.0 -lgstpbutils-1.0 -lgstvideo-1.0 -lgstbase-1.0 -lgstreamer-1.0 -lgudev-1.0 -lgobject-2.0 -lglib-2.0
}
(build_codecs_plugin)

PKG=$WORK/pkg
rm -rf "$PKG"
install -Dm755 "$WORK/target/aarch64-unknown-linux-gnu/release/cloudkey-media" "$PKG/usr/bin/cloudkey-media"
install -Dm644 "$SRC/data/cloudkey-media@.service" "$PKG/usr/lib/systemd/system/cloudkey-media@.service"
aarch64-linux-gnu-gcc -shared -fPIC -s -O2 -Wall -Werror -o "$WORK/browser-keys.so" "$SRC/browser/keys.c"
install -Dm644 "$WORK/browser-keys.so" "$PKG/usr/lib/cloudkey-media/browser-keys.so"
aarch64-linux-gnu-gcc -shared -fPIC -s -O2 -Wall -Werror -o "$WORK/browser-decoder.so" "$SRC/browser/decoder.c"
install -Dm644 "$WORK/browser-decoder.so" "$PKG/usr/lib/cloudkey-media/browser-decoder.so"
install -Dm644 "$WORK/libgstvideo4linux2.so" "$PKG/usr/lib/cloudkey-media/gstreamer-1.0/libgstvideo4linux2.so"
install -Dm644 "$WORK/libgstv4l2codecs.so" "$PKG/usr/lib/cloudkey-media/gstreamer-1.0/libgstv4l2codecs.so"
install -Dm644 -t "$PKG/usr/share/doc/cloudkey-media" "$SRC"/patches/gstreamer/*.patch "$SRC"/patches/gstreamer-bad/*.patch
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
Suggests: cog, gstreamer1.0-alsa, gstreamer1.0-gl, gstreamer1.0-libav, gstreamer1.0-plugins-bad, gstreamer1.0-plugins-good
Recommends: libasound2t64, libass9, libbz2-1.0, libdav1d7, libdisplay-info2, libdrm2, libgnutls30t64, liblua5.2-0, libplacebo349, zlib1g
Homepage: https://github.com/RayTrunk/cloudkey-media
Description: TV interface for Linux TV boxes
 Home screen with live TV, radio and weather, shown directly on the console.
 Playback uses mpv.
EOF
# systemd has to notice a new or changed unit.
printf '#!/bin/sh\n[ ! -d /run/systemd/system ] || systemctl daemon-reload\n' | tee "$PKG/DEBIAN/postinst" > "$PKG/DEBIAN/postrm"
chmod 755 "$PKG/DEBIAN/postinst" "$PKG/DEBIAN/postrm"
if grep -rlaF -e "$HOME/" -e "$WORK/" "$PKG"; then echo "ERROR: these files contain paths of this computer" >&2; exit 1; fi
DEB=$WORK/cloudkey-media_${VERSION}_arm64.deb
dpkg-deb --root-owner-group --build "$PKG" "$DEB"
sha256sum "$DEB"
