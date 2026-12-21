#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
. "$(dirname "$0")/testlib.sh"

assert_eq "a" "a" "equal strings pass"
assert_contains "hello world" "lo wo" "substring found"
assert_status 3 "exit status captured" -- sh -c 'exit 3'
d=$(test_tmpdir)
[ -d "$d" ]; assert_eq 0 "$?" "tmpdir survives the subshell"

# a failing assertion must be counted, not abort the file
( . "$(dirname "$0")/testlib.sh"; assert_eq x y "expected failure" >/dev/null 2>&1; test_done >/dev/null 2>&1 )
assert_eq 1 "$?" "test_done exits 1 after a failure"
test_done
