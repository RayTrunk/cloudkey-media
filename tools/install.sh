#!/bin/sh
# Sets up everything for cloudkey-media on Debian 13 (arm64): the package, mpv, the browser for YouTube, and the
# start at every boot. Can be run again for an update.
#
#   sudo sh install.sh [--no-youtube] [USER]
#
# USER is the one the TV interface runs as, normally whoever called sudo. The files that belong to it have to be
# in the same directory:
#   cloudkey-media_VERSION_arm64.deb
#   cloudkey-media-arm64.tar.gz        ffmpeg and mpv with hardware decoding; without it mpv of Debian is used
set -eu

die() { echo "install.sh: $*" >&2; exit 1; }
step() { printf '\n== %s\n' "$*"; }

YOUTUBE=yes
NAME=${SUDO_USER:-}
for arg; do
	case $arg in
	--no-youtube) YOUTUBE=no ;;
	-*) sed -n '5p' "$0"; exit 1 ;;
	*) NAME=$arg ;;
	esac
done

# Check everything first, so that nothing is left half done.
[ "$(id -u)" = 0 ] || die "has to run as root: sudo sh $0"
[ "$(dpkg --print-architecture)" = arm64 ] || die "this package is for arm64 only"
[ "$(. /etc/os-release; echo "$ID ${VERSION_ID:-}")" = "debian 13" ] || die "needs Debian 13"
[ -d /run/systemd/system ] || die "needs systemd"
[ -n "$NAME" ] && [ "$NAME" != root ] || die "give the user for the TV interface: sudo sh $0 USER"
id "$NAME" > /dev/null 2>&1 || die "there is no user $NAME"

DIR=$(cd "$(dirname "$0")" && pwd)
DEB=$(find "$DIR" -maxdepth 1 -name 'cloudkey-media_*_arm64.deb' | sort -V | tail -n 1)
[ -n "$DEB" ] || die "cloudkey-media_VERSION_arm64.deb is missing in $DIR"
dpkg-deb --info "$DEB" > /dev/null || die "$DEB is damaged"
MEDIA=$DIR/cloudkey-media-arm64.tar.gz
if [ -f "$MEDIA" ]; then
	FILES=$(tar -tzf "$MEDIA") || die "$MEDIA is damaged"
	! echo "$FILES" | grep -v '^opt/cloudkey-media/' | grep -q . || die "$MEDIA has unexpected files"
fi

export DEBIAN_FRONTEND=noninteractive
step "Installing $(basename "$DEB")"
apt-get update
# The recommended packages are the libraries of mpv.
apt-get install -y --allow-downgrades -o APT::Install-Recommends=true "$DEB"

if [ -f "$MEDIA" ]; then
	step "Unpacking ffmpeg and mpv to /opt/cloudkey-media"
	tar -xzf "$MEDIA" -C / --no-same-owner
elif [ ! -x /opt/cloudkey-media/bin/mpv ]; then
	step "Installing mpv of Debian (without the video decoder of most boxes)"
	apt-get install -y --no-install-recommends mpv
fi

if [ $YOUTUBE = yes ]; then
	step "Installing the browser for YouTube"
	apt-get install -y --no-install-recommends cog gstreamer1.0-alsa gstreamer1.0-gl \
		gstreamer1.0-plugins-bad gstreamer1.0-plugins-good
fi

step "Starting the TV interface for $NAME, now and at every boot"
systemctl enable "cloudkey-media@$NAME"
systemctl restart "cloudkey-media@$NAME"
sleep 5
systemctl is-active --quiet "cloudkey-media@$NAME" ||
	die "it did not start, see: journalctl -u cloudkey-media@$NAME"
printf '\nDone. The home screen is on the TV. To stop it: sudo systemctl stop cloudkey-media@%s\n' "$NAME"
