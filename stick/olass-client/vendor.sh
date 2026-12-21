#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Run by build-freerdp.job, as the build user, with network access: vendor
# the crates of olass-client for the offline abuild build.
#
# Usage: vendor.sh PKGDIR CRATES_OUT
# PKGDIR holds the APKBUILD and olass-client-VERSION.tar.gz (made by
# build-freerdp.sh from the tracked files of client/ and VERSION). Writes
# PKGDIR/olass-client-vendor.tar.gz (vendor/ and the cargo source
# replacement in vendor-config.toml) and CRATES_OUT, one line per crate:
# name, version, licence and where cargo took it from (registry, or git
# URL with the commit).
set -eu
[ $# -eq 2 ] && [ -d "$1" ] || { echo "usage: $0 PKGDIR CRATES_OUT" >&2; exit 2; }
PKGDIR=$1 CRATES=$2
v=$(sed -n 's/^pkgver=\([^ ]*\).*/\1/p' "$PKGDIR/APKBUILD")
w=$(mktemp -d "$PKGDIR/vendor-work.XXXXXX")
trap 'rm -rf "$w"' EXIT
trap 'exit 130' INT TERM
tar -xzf "$PKGDIR/olass-client-$v.tar.gz" -C "$w"
m="olass-client-$v/client/Cargo.toml"
# --locked: Cargo.lock is the pin; cargo checks every download against it.
( cd "$w" && cargo vendor --locked --versioned-dirs --manifest-path "$m" vendor > vendor-config.toml )
grep -q '^directory = "vendor"$' "$w/vendor-config.toml" || { echo "vendor.sh: unexpected cargo vendor config" >&2; exit 1; }
# Same bytes for the same Cargo.lock: fixed order, owner and dates.
( cd "$w" && tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -cf - vendor vendor-config.toml ) |
    gzip -n > "$PKGDIR/olass-client-vendor.tar.gz"
# Offline: cargo vendor has just filled CARGO_HOME with exactly these crates.
cargo metadata --format-version 1 --locked --offline --manifest-path "$w/$m" |
    jq -r '.packages[] | select(.source != null) | "\(.name)  \(.version)  \(.license // "-")  \(.source)"' |
    sort > "$CRATES"
[ -s "$CRATES" ] || { echo "vendor.sh: no crates listed" >&2; exit 1; }
