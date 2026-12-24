#!/bin/bash
# Packs everything that install.sh needs into one file for the box.
#
#   tools/build-bundle.sh WORK_DIR MEDIA_ARCHIVE
#
# WORK_DIR contains the package from build-deb.sh. MEDIA_ARCHIVE is cloudkey-media-arm64.tar.gz of the X96H project.
set -euo pipefail

[ $# = 2 ] || { sed -n '4p' "$0"; exit 1; }
SRC=$(realpath "$(dirname "$0")/..")
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$SRC/Cargo.toml" | head -1)
NAME=cloudkey-media-$VERSION
OUT=$(realpath "$1")/$NAME-arm64.tar
TMP=$(mktemp -d)
trap 'rm -r "$TMP"' EXIT
mkdir "$TMP/$NAME"
install -m644 "$1/cloudkey-media_${VERSION}_arm64.deb" "$TMP/$NAME/"
install -m644 "$2" "$TMP/$NAME/cloudkey-media-arm64.tar.gz"
install -m755 "$SRC/tools/install.sh" "$TMP/$NAME/"
tar -C "$TMP" --owner=0 --group=0 --numeric-owner -cf "$OUT" "$NAME"
sha256sum "$OUT"
