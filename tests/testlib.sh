# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Tiny assertion helpers for tests/*.test.sh (sourced).
_T_FAIL=0 _T_PASS=0
# Messages in English whatever the developer's locale; the catalogs from the repo, not /usr/lib.
SD_LANG=en SD_LANG_DIR=$(cd "$(dirname "$0")/../lang" && pwd); export SD_LANG SD_LANG_DIR
. "$SD_LANG_DIR/i18n.sh"   # msg, used by the libraries under test
# Created at source time: test_tmpdir runs in $(...) subshells, whose EXIT trap would delete it.
_T_TMP=$(mktemp -d); trap 'rm -rf "$_T_TMP"' EXIT
_t_ok() { _T_PASS=$((_T_PASS + 1)); }
_t_ko() { _T_FAIL=$((_T_FAIL + 1)); printf 'FAIL: %s\n' "$1" >&2; }
assert_eq() { if [ "$1" = "$2" ]; then _t_ok; else _t_ko "$3 (expected [$1], got [$2])"; fi; }
assert_contains() { case $1 in *"$2"*) _t_ok ;; *) _t_ko "$3 ([$2] not in [$1])" ;; esac; }
assert_status() {   # assert_status CODE MSG -- CMD...
    _want=$1 _msg=$2; shift 3
    "$@" >/dev/null 2>&1; _got=$?
    assert_eq "$_want" "$_got" "$_msg"
}
test_tmpdir() { mktemp -d "$_T_TMP/t.XXXXXX"; }
test_done() {
    printf '%s: %d passed, %d failed\n' "${0##*/}" "$_T_PASS" "$_T_FAIL"
    [ "$_T_FAIL" -eq 0 ]
    exit $?
}
