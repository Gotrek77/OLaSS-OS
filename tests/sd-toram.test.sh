#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
. "$(dirname "$0")/testlib.sh"
. "$(dirname "$0")/../stick/files/sd-toram-lib.sh"
MB=1048576
# 317 MB modloop (Alpine 3.25) on a 4 GB laptop: fits
assert_status 0 "fits with plenty of RAM" -- sd_toram_fits $((317 * MB)) 3000000
# copy + 512 MB margin: exact limit fits, one kB less does not
assert_status 0 "fits at the exact limit" -- sd_toram_fits $((317 * MB)) $((317 * 1024 + 524288))
assert_status 1 "refused one kB under the limit" -- sd_toram_fits $((317 * MB)) $((317 * 1024 + 524287))
assert_status 1 "refused on 512 MB machine" -- sd_toram_fits $((317 * MB)) 450000
assert_status 1 "refused when size unknown" -- sd_toram_fits "" 3000000
assert_status 1 "refused when RAM unknown" -- sd_toram_fits $((317 * MB)) ""

# The "you can remove the stick" note must not outlive the stick: deleted once its block device is gone.
d=$(test_tmpdir)
echo note > "$d/note"; mkdir "$d/sdb1"
sd_toram_clear_when_gone "$d/note" "$d/sdb1" 0.1 & pid=$!
sleep 0.4
assert_eq note "$(cat "$d/note" 2>/dev/null)" "note kept while the stick is still there"
rmdir "$d/sdb1"; wait "$pid"
[ ! -e "$d/note" ] && _t_ok || _t_ko "note deleted once the stick is pulled out"
echo note > "$d/note2"
sd_toram_clear_when_gone "$d/note2" "$d/gone" 0.1
[ ! -e "$d/note2" ] && _t_ok || _t_ko "stick already gone: note deleted at once"

# sd-toram runs as root: its note must not live in the display-owned /run/olass, where a symlink
# planted by the session user would redirect root's write to any file. Every reader uses the same path.
S="$(dirname "$0")/../stick/files"
note=$(sed -n 's/^NOTE=\([^ ]*\).*/\1/p' "$S/sd-toram")
case $note in /run/olass/*|'') _t_ko "root-written note outside the display-owned dir ($note)" ;; *) _t_ok ;; esac
assert_contains "$(cat "$S/sd-notice")" "$note" "sd-notice reads the note sd-toram writes"
assert_contains "$(cat "$S/sd-status")" "$note" "sd-status reads the note sd-toram writes"
test_done
