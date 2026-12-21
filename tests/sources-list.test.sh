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
EOF
out=$(sh "$GEN" "$d/APKINDEX" 3.25.0 0.1.5 fc2fffaa)
assert_contains "$out" "OLaSS-OS 0.1.5 - sources" "title carries the version"
assert_contains "$out" "tag v0.1.5" "points to the release tag"
assert_contains "$out" "distfiles/v3.25/" "points to Alpine's distfiles"
assert_contains "$out" "aports/-/tree/v3.25.0" "boot files point to the ISO's aports tag"
assert_eq 1 "$(echo "$out" | grep -c '^busybox  1.38.0-r13  GPL-2.0-only  4d62dac8$')" "one row per origin and version"
assert_contains "$out" "busybox  1.38.0-r9  GPL-2.0-only  670c4c33" "older version listed too"
assert_contains "$out" "freerdp  3.33.1-r100  Apache-2.0  fc2fffaa (rebuilt)" "our FreeRDP points to our aports commit"
assert_status 2 "fails without arguments" -- sh "$GEN"
assert_status 2 "fails on a missing index" -- sh "$GEN" "$d/none" 3.25.0 0.1.5 x
test_done
