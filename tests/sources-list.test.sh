#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# stick/jobs/sources-list.sh against a small APKINDEX in Alpine's format.
. "$(dirname "$0")/testlib.sh"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
GEN="$ROOT/stick/jobs/sources-list.sh"
d=$(test_tmpdir)
# Two binary packages of one origin, a second version of it, and our
# FreeRDP, which has no c: line. The last block has no trailing blank line.
cat > "$d/APKINDEX" <<'EOF'
P:busybox
V:1.38.0-r13
L:GPL-2.0-only
o:busybox
c:4d62dac8

P:busybox-binsh
V:1.38.0-r13
L:GPL-2.0-only
o:busybox
c:4d62dac8

P:busybox
V:1.38.0-r9
L:GPL-2.0-only
o:busybox
c:670c4c33

P:freerdp-libs
V:3.33.1-r100
L:Apache-2.0
o:freerdp

P:olass-client
V:0.1.5-r0
L:GPL-3.0-or-later
o:olass-client
EOF
out=$(sh "$GEN" "$d/APKINDEX" 3.25.0 0.1.5 fc2fffaa)
assert_contains "$out" "OLaSS-OS 0.1.5 - sources" "title carries the version"
assert_contains "$out" "tag v0.1.5" "points to the release tag"
assert_contains "$out" "distfiles/v3.25/" "points to Alpine's distfiles"
assert_contains "$out" "aports/-/tree/v3.25.0" "boot files point to the ISO's aports tag"
assert_eq 1 "$(echo "$out" | grep -c '^busybox  1.38.0-r13  GPL-2.0-only  4d62dac8$')" "one row per origin and version"
assert_contains "$out" "busybox  1.38.0-r9  GPL-2.0-only  670c4c33" "older version listed too"
assert_contains "$out" "freerdp  3.33.1-r100  Apache-2.0  fc2fffaa (rebuilt)" "our FreeRDP points to our aports commit"
assert_contains "$out" "olass-client  0.1.5-r0  GPL-3.0-or-later  OLaSS-OS v0.1.5 (client/)" "olass-client points to the repository"
assert_eq "" "$(echo "$out" | grep 'crates.io-index')" "no crate section without a crate list"
# The crate list build-freerdp.job writes (vendor.sh): name, version, licence, source.
cat > "$d/crates" <<'EOF'
adler2  2.0.1  0BSD OR MIT OR Apache-2.0  registry+https://github.com/rust-lang/crates.io-index
ironrdp  0.19.0  MIT OR Apache-2.0  git+https://github.com/Devolutions/IronRDP?rev=a150b28#a150b280e2ff1ec5dd0ea8fe3f3491c29c7cf842
EOF
SHA=00d11d81a7ac781a1da346a4f96d49562972199d6b0c26ffdcea1888c65fa8a2
out=$(sh "$GEN" "$d/APKINDEX" 3.25.0 0.1.5 fc2fffaa "$d/crates" "$SHA")
assert_contains "$out" "https://github.com/Gotrek77/OLaSS-OS/releases/download/v0.1.5/olass-client-vendor.tar.gz" \
    "crate sources point to the release asset of this version"
assert_contains "$out" "sha256 $SHA" "with the tarball's sha256"
assert_contains "$out" "/usr/share/licenses/olass-client/THIRD-PARTY.txt.gz" "names the licence file on the stick"
assert_eq "" "$(echo "$out" | grep 'build/repo')" "no build-machine path for the crate sources"
assert_contains "$out" "adler2  2.0.1  0BSD OR MIT OR Apache-2.0  registry+https://github.com/rust-lang/crates.io-index" "crates.io crate listed"
assert_contains "$out" "ironrdp  0.19.0  MIT OR Apache-2.0  git+https://github.com/Devolutions/IronRDP?rev=a150b28#a150b280" "git crate listed with its commit"
assert_contains "$out" "busybox  1.38.0-r13" "packages still listed with a crate list"
assert_status 2 "fails on a missing crate list" -- sh "$GEN" "$d/APKINDEX" 3.25.0 0.1.5 x "$d/none" "$SHA"
assert_status 2 "fails on a crate list without its sha256" -- sh "$GEN" "$d/APKINDEX" 3.25.0 0.1.5 x "$d/crates"
assert_status 2 "fails on a malformed sha256" -- sh "$GEN" "$d/APKINDEX" 3.25.0 0.1.5 x "$d/crates" abc
assert_status 2 "fails without arguments" -- sh "$GEN"
assert_status 2 "fails on a missing index" -- sh "$GEN" "$d/none" 3.25.0 0.1.5 x
test_done
