#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
. "$(dirname "$0")/testlib.sh"
. "$(dirname "$0")/../stick/files/sd-client-lib.sh"
d=$(test_tmpdir)
FP=9a4d380a9e997e0067f0e7ab42555c04ad044ae28ad99a02442eaaec388786c4
PW=Abcdefghijklmnopqrstuvwxyz012345
good() { printf 'SD_HOST=mydesktop\nSD_USER=olass\nSD_PASS=%s\nSD_CERT_SHA256=%s\n' "$PW" "$FP"; }

good > "$d/ok"
assert_status 0 "valid config loads" -- sd_conf_load "$d/ok"
sd_conf_load "$d/ok"
assert_eq mydesktop "$SD_HOST" "host read"
assert_eq "$FP" "$SD_CERT_SHA256" "fingerprint read"
assert_eq "" "$SD_HOST_ADDR" "host addr empty by default"

printf 'SD_CERT_SHA256=9A:4D:38:0A:9E:99:7E:00:67:F0:E7:AB:42:55:5C:04:AD:04:4A:E2:8A:D9:9A:02:44:2E:AA:EC:38:87:86:C4\n' > "$d/colon"
good | grep -v CERT >> "$d/colon"
sd_conf_load "$d/colon"; assert_eq "$FP" "$SD_CERT_SHA256" "colons and upper case normalised"

assert_status 1 "missing file fails" -- sd_conf_load "$d/nope"
good | sed 's/^SD_HOST=.*/SD_HOST=bad;rm -rf \//' > "$d/inj"
assert_status 1 "host with shell chars rejected" -- sd_conf_load "$d/inj"
good | sed 's/^SD_PASS=.*/SD_PASS=short/' > "$d/pw"
assert_status 1 "short password rejected" -- sd_conf_load "$d/pw"
good | sed 's/^SD_CERT_SHA256=.*/SD_CERT_SHA256=abc/' > "$d/fp"
assert_status 1 "short fingerprint rejected" -- sd_conf_load "$d/fp"
good | sed 's/^SD_USER=.*/SD_USER=/' > "$d/u"
assert_status 1 "empty user rejected" -- sd_conf_load "$d/u"
{ good; echo 'SD_HOST_ADDR=10.0.2.2'; } > "$d/addr"
sd_conf_load "$d/addr"; assert_eq 10.0.2.2 "$SD_HOST_ADDR" "test host addr read"
{ good; echo 'SD_HOST_ADDR=$(reboot)'; } > "$d/addr2"
assert_status 1 "bad host addr rejected" -- sd_conf_load "$d/addr2"
err=$(sd_conf_load "$d/pw" 2>&1)
assert_contains "$err" "SD_PASS" "error names the bad key"
# SD_CLIENT picks the client in sd-session: FreeRDP unless sd.conf asks for olass.
sd_conf_load "$d/ok"; assert_eq freerdp "$SD_CLIENT" "client defaults to freerdp"
{ good; echo 'SD_CLIENT=olass'; } > "$d/olass"
sd_conf_load "$d/olass"; assert_eq olass "$SD_CLIENT" "olass client accepted"
# opendisplay: no host needed, but one that is there must be valid.
echo 'SD_CLIENT=opendisplay' > "$d/od"
assert_status 0 "opendisplay without a host accepted" -- sd_conf_load "$d/od"
{ good; echo 'SD_CLIENT=opendisplay'; } > "$d/od2"
assert_status 0 "opendisplay with a host accepted" -- sd_conf_load "$d/od2"
printf 'SD_CLIENT=opendisplay\nSD_HOST=pc\n' > "$d/od3"
assert_status 1 "opendisplay with half a host refused" -- sd_conf_load "$d/od3"
{ good; echo 'SD_CLIENT=x'; } > "$d/client"
assert_status 1 "unknown client rejected" -- sd_conf_load "$d/client"
assert_contains "$(sd_conf_load "$d/client" 2>&1)" "SD_CLIENT" "error names SD_CLIENT"
test_done
