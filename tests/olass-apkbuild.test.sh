#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# The olass-client APKBUILD's licence file (_third_party), against a fake
# vendor/ directory: no abuild, no cargo.
. "$(dirname "$0")/testlib.sh"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
d=$(test_tmpdir)
v="$d/vendor"
mkdir -p "$v/ironrdp-core-0.3.1" "$v/ironrdp-str-0.2.2" "$v/drm-fourcc-2.2.0" "$v/winscard-0.5.0" \
    "$v/with-file-1.0.0" "$v/gpl-only-1.0.0" "$v/mit-and-zlib-1.0.0"
echo "MIT TEXT" > "$v/ironrdp-core-0.3.1/LICENSE-MIT"
echo "APACHE TEXT" > "$v/ironrdp-core-0.3.1/LICENSE-APACHE"
printf '[package]\nname = "ironrdp-str"\nauthors = [\n    "Devolutions Inc. <infos@devolutions.net>",\n]\nlicense = "MIT OR Apache-2.0"\n' \
    > "$v/ironrdp-str-0.2.2/Cargo.toml"
printf 'authors = ["Daniel Franklin <daniel@danielzfranklin.org>"]\nlicense = "MIT"\n' > "$v/drm-fourcc-2.2.0/Cargo.toml"
printf 'authors = ["Devolutions Inc. <infos@devolutions.net>"]\nlicense = "MIT/Apache-2.0"\n' > "$v/winscard-0.5.0/Cargo.toml"
printf 'license = "MIT"\n' > "$v/with-file-1.0.0/Cargo.toml"
echo "OWN LICENCE" > "$v/with-file-1.0.0/LICENSE"
printf 'license = "GPL-2.0-only"\n' > "$v/gpl-only-1.0.0/Cargo.toml"
printf 'license = "MIT AND Zlib"\n' > "$v/mit-and-zlib-1.0.0/Cargo.toml"
mkdir -p "$v/openh264-0.9.10" "$v/openh264-sys2-0.9.10/upstream" "$v/other-bsd-1.0.0"
printf 'authors = ["Ralf Biedert <rb@xr.io>"]\nlicense = "BSD-2-Clause"\n' > "$v/openh264-0.9.10/Cargo.toml"
cp "$v/openh264-0.9.10/Cargo.toml" "$v/openh264-sys2-0.9.10/Cargo.toml"
cp "$v/openh264-0.9.10/Cargo.toml" "$v/other-bsd-1.0.0/Cargo.toml"
echo "CISCO BSD2 TEXT" > "$v/openh264-sys2-0.9.10/upstream/LICENSE"
mkdir -p "$v/cros-libva-0.0.13" "$v/cros-codecs-0.0.5" "$v/other-bsd3-1.0.0"
printf 'authors = ["The Chromium OS Authors"]\nlicense = "BSD-3-Clause"\n' > "$v/cros-libva-0.0.13/Cargo.toml"
cp "$v/cros-libva-0.0.13/Cargo.toml" "$v/other-bsd3-1.0.0/Cargo.toml"
echo "CHROMIUMOS BSD3 TEXT" > "$v/cros-codecs-0.0.5/LICENSE"

# third CRATE...: _third_party on those crates, then "rc=N" with its status; die as in abuild.
third() {
    printf '%s\n' "$@" | (
        die() { echo "DIE: $*"; exit 1; }
        . "$ROOT/stick/olass-client/APKBUILD"
        srcdir=$d pkgver=9.9.9 builddir=$d
        _third_party || die "licence file failed"
    ) 2>&1
    echo "rc=$?"
}

out=$(third ironrdp-str-0.2.2)
assert_contains "$out" 'authors = [' "declared authors kept"
assert_contains "$out" '"Devolutions Inc. <infos@devolutions.net>",' "multi-line authors kept"
assert_contains "$out" 'license = "MIT OR Apache-2.0"' "declared licence kept"
assert_contains "$out" "---- MIT licence text (from ironrdp-core-0.3.1/LICENSE-MIT)
MIT TEXT" "MIT text added from ironrdp-core"
assert_contains "$out" "---- Apache-2.0 licence text (from ironrdp-core-0.3.1/LICENSE-APACHE)
APACHE TEXT" "Apache text added from ironrdp-core"
assert_contains "$out" "rc=0" "succeeds"

out=$(third drm-fourcc-2.2.0)
assert_contains "$out" "MIT TEXT" "MIT-only crate: MIT text"
case $out in *"APACHE TEXT"*) _t_ko "MIT-only crate: no Apache text" ;; *) _t_ok ;; esac

assert_contains "$(third winscard-0.5.0)" "MIT TEXT
" "MIT/Apache-2.0 (old syntax): MIT text"
assert_contains "$(third winscard-0.5.0)" "APACHE TEXT" "MIT/Apache-2.0 (old syntax): Apache text"

out=$(third with-file-1.0.0)
assert_contains "$out" "---- LICENSE
OWN LICENCE" "a crate's own licence file is used"
case $out in *"MIT TEXT"*) _t_ko "no standard text when the crate ships its own" ;; *) _t_ok ;; esac

out=$(third ironrdp-str-0.2.2 gpl-only-1.0.0)
assert_contains "$out" "DIE: crate gpl-only-1.0.0 ships no licence file and declares 'GPL-2.0-only'" "unknown licence stops"
assert_contains "$out" "rc=1" "unknown licence: failure status"
out=$(third mit-and-zlib-1.0.0)
assert_contains "$out" "DIE: crate mit-and-zlib-1.0.0 ships no licence file and declares 'MIT AND Zlib'" \
    "MIT with another licence stops: the MIT text alone would not do"
out=$(third openh264-0.9.10 openh264-sys2-0.9.10)
assert_contains "$out" 'authors = ["Ralf Biedert <rb@xr.io>"]' "openh264: declared authors kept"
assert_contains "$out" "==== openh264-0.9.10 ====" "openh264 listed"
assert_eq 2 "$(printf '%s\n' "$out" | grep -c '^---- BSD-2-Clause licence text (from openh264-sys2-0.9.10/upstream/LICENSE)$')" \
    "both openh264 crates get the BSD-2-Clause text"
assert_contains "$out" "CISCO BSD2 TEXT" "the text is the one openh264-sys2 carries"
assert_contains "$out" "rc=0" "openh264 crates: succeeds"
out=$(third other-bsd-1.0.0)
assert_contains "$out" "DIE: crate other-bsd-1.0.0 ships no licence file and declares 'BSD-2-Clause'" \
    "another BSD-2-Clause crate without a licence file stops"
assert_contains "$out" "rc=1" "another BSD-2-Clause crate: failure status"
rm -r "$v/openh264-sys2-0.9.10"
assert_contains "$(third openh264-0.9.10)" "DIE: no openh264-sys2 in vendor/" "no source for the BSD-2-Clause text stops"
out=$(third cros-libva-0.0.13 cros-codecs-0.0.5)
assert_contains "$out" "---- BSD-3-Clause licence text (from cros-codecs-0.0.5/LICENSE)" "cros-libva gets the BSD-3-Clause text of cros-codecs"
assert_eq 2 "$(printf '%s\n' "$out" | grep -c '^CHROMIUMOS BSD3 TEXT$')" "once for cros-libva, once as the own file of cros-codecs"
assert_contains "$out" "rc=0" "ChromeOS crates: succeeds"
out=$(third other-bsd3-1.0.0)
assert_contains "$out" "DIE: crate other-bsd3-1.0.0 ships no licence file and declares 'BSD-3-Clause'" \
    "another BSD-3-Clause crate without a licence file stops"
rm -r "$v/cros-codecs-0.0.5"
assert_contains "$(third cros-libva-0.0.13)" "DIE: no cros-codecs in vendor/" "no source for the BSD-3-Clause text stops"
out=$(third missing-0.1.0)
assert_contains "$out" "DIE: linked crate missing-0.1.0 not in vendor/" "missing crate stops"
assert_contains "$out" "rc=1" "missing crate: failure status"

# The OpenDisplay crates are GPL-3.0-only like this project, whose LICENSE has the text.
mkdir -p "$v/opendisplay-proto-1.37.1" "$v/other-gpl3-1.0.0"
echo "GPL3 TEXT" > "$d/LICENSE"
echo 'license = "GPL-3.0-only"' | tee "$v/opendisplay-proto-1.37.1/Cargo.toml" > "$v/other-gpl3-1.0.0/Cargo.toml"
assert_contains "$(third opendisplay-proto-1.37.1)" "GPL3 TEXT

rc=0" "OpenDisplay crate: GPL-3.0 text from our LICENSE"
assert_contains "$(third other-gpl3-1.0.0)" "rc=1" "any other GPL crate without a licence file stops the build"

# The package must never listen without encryption: that code is behind a cargo feature.
if git -C "$ROOT" rev-parse --git-dir >/dev/null 2>&1; then
    assert_eq "client/src/commit.txt: export-subst: set" "$(git -C "$ROOT" check-attr export-subst client/src/commit.txt)" \
        "the package learns its commit from git archive"
fi
assert_eq '$Format:%h$' "$(cat "$ROOT/client/src/commit.txt")" "no commit written by hand"
assert_eq "" "$(grep -E -- '--(all-)?features|plain-listener' "$ROOT/stick/olass-client/APKBUILD")" "the package enables no cargo feature"
assert_eq "plain-listener = []" "$(sed -n '/^\[features\]/,/^\[dev/p' "$ROOT/client/Cargo.toml" | grep -E '^[a-z-]+ =')" "no feature is on by default"

# package() must not pipe _third_party: a die there would only end a subshell.
assert_eq "" "$(grep -n '_third_party[^|]*|[^|]' "$ROOT/stick/olass-client/APKBUILD")" "_third_party not piped"
test_done
