#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# fetch_iso must refuse an ISO whose signature does not check out against the
# release key in the repository. A throw-away key stands in for Alpine's, and
# the ISO and its signature are already in the cache, so nothing is downloaded.
. "$(dirname "$0")/testlib.sh"
command -v gpg >/dev/null || { echo "fetch-iso.test.sh: skipped, no gpg"; exit 0; }
d=$(test_tmpdir)
export GNUPGHOME="$d/gnupg"; mkdir -m 700 "$GNUPGHOME"
gpg -q --batch --passphrase '' --quick-gen-key "test <t@example.invalid>" ed25519 sign never 2>/dev/null
gpg -q --armor --export > "$d/key.asc"

ROOT_DIR="$d/root" . "$(dirname "$0")/../lib.sh"
# shellcheck disable=SC2034  # read by fetch_iso, sourced from lib.sh
ALPINE_KEY="$d/key.asc" ALPINE_ISO="$d/root/cache/alpine.iso"
mkdir -p "$d/root/cache"; echo "an iso" > "$ALPINE_ISO"
gpg -q --batch --detach-sign --armor -o "$ALPINE_ISO.asc" "$ALPINE_ISO"
unset GNUPGHOME   # fetch_iso must not depend on the caller's keyring

assert_status 0 "signed ISO accepted" -- fetch_iso
echo "tampered" >> "$ALPINE_ISO"
assert_status 1 "tampered ISO refused" -- sh -c ". '$(dirname "$0")/../lib.sh'; ALPINE_KEY='$d/key.asc' ALPINE_ISO='$ALPINE_ISO'; fetch_iso"
[ ! -e "$ALPINE_ISO" ] && _t_ok || _t_ko "tampered ISO deleted, so the next build downloads it again"
test_done
