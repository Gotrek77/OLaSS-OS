#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# test-vm.sh's argument parsing and per-client settings, sourced with TV_LIB=1:
# no VM, no grd, nothing touched on the host.
. "$(dirname "$0")/testlib.sh"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
TV_LIB=1 ROOT_DIR=$ROOT; export TV_LIB ROOT_DIR
. "$ROOT/test-vm.sh"
set +eu   # test-vm.sh sets -eu: a failing assertion must not end the test file
# parse ARGS...: print what tv_parse_args set, in a subshell (die exits).
parse() { (tv_parse_args "$@" && echo "$CLIENT $KEEP $BADCERT [$MEASURE] $RDP_PROC") 2>&1; }

assert_eq "freerdp 0 0 [] xfreerdp3" "$(parse)" "FreeRDP is the default"
assert_eq "olass 0 0 [] olass-client" "$(parse --client olass)" "--client olass, two words"
assert_eq "olass 0 0 [] olass-client" "$(parse --client=olass)" "--client=olass"
assert_eq "freerdp 0 0 [] xfreerdp3" "$(parse --client freerdp)" "--client freerdp"
assert_eq "olass 0 1 [] olass-client" "$(parse --client olass --bad-cert)" "--client with --bad-cert"
assert_eq "olass 1 0 [60] olass-client" "$(parse --measure=60 --keep --client olass)" "order does not matter"
assert_status 1 "unknown client refused" -- sh -c '. "$ROOT_DIR/test-vm.sh"; tv_parse_args --client x'
assert_status 1 "--client without a value refused" -- sh -c '. "$ROOT_DIR/test-vm.sh"; tv_parse_args --client'
assert_status 1 "unknown option refused" -- sh -c '. "$ROOT_DIR/test-vm.sh"; tv_parse_args --nope'
assert_status 1 "non-numeric --measure refused" -- sh -c '. "$ROOT_DIR/test-vm.sh"; tv_parse_args --measure=x'
assert_contains "$(parse --client x)" "freerdp or olass" "the error names the valid clients"
assert_contains "$(parse --client)" "--client needs freerdp or olass" "a bare --client says what it needs"
assert_contains "$(parse --nope)" "usage: " "an unknown option prints the usage"
assert_contains "$(parse --nope)" "[--client freerdp|olass]" "the usage names --client"
assert_contains "$(parse --measure=x)" "--measure needs a number of seconds" "a bad --measure says why"

# Per-client settings used by the checks.
assert_eq "freerdp exit|freerdp exit 143" "$(tv_parse_args; echo "$END_ALL|$END_BAD")" "FreeRDP attempts are counted by exit code"
assert_eq "olass-client end|olass-client end CertMismatch" \
    "$(tv_parse_args --client olass; echo "$END_ALL|$END_BAD")" "olass attempts are counted by session end"
assert_eq "xfreerdp3 /args-from:stdin" "$(tv_parse_args; echo "$RDP_CMD")" "FreeRDP command line"
assert_eq "/usr/bin/olass-client run --conf /etc/olass/sd.conf" \
    "$(tv_parse_args --client olass; echo "$RDP_CMD")" "olass-client command line"
assert_eq "olass-client" "$(tv_parse_args --client olass; echo "$MEASURE_PROCS")" "olass measures its own process"
assert_eq "xfreerdp3 Xwayland cage foot" "$(tv_parse_args; echo "$MEASURE_PROCS")" "FreeRDP measures the cage session"

# sd-measure's lines in the serial output: every client's process name passes, noise does not.
serial='sd-measure 60 xfreerdp3 Xwayland cage foot
xfreerdp3 cpu_pct=12 rss_kb=81234
Xwayland cpu_pct=3 rss_kb=40000
olass-client cpu_pct=7 rss_kb=20000
cage absent
foot absent here
~ # '
assert_eq "MEASURE xfreerdp3 cpu_pct=12 rss_kb=81234
MEASURE Xwayland cpu_pct=3 rss_kb=40000
MEASURE olass-client cpu_pct=7 rss_kb=20000
MEASURE cage absent" "$(printf '%s\n' "$serial" | measure_lines)" "measure lines kept, command echo and prompt dropped"
assert_eq "" "$(printf 'sd-measure 60 olass-client\n~ # \n' | measure_lines)" "no result lines: empty, no error"
test_done
