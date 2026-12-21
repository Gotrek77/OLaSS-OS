#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
. "$(dirname "$0")/testlib.sh"
. "$(dirname "$0")/../stick/files/sd-client-lib.sh"

assert_eq 2  "$(sd_next_backoff 0)"  "first backoff 2s"
assert_eq 4  "$(sd_next_backoff 2)"  "doubles"
assert_eq 8  "$(sd_next_backoff 4)"  "doubles again"
assert_eq 15 "$(sd_next_backoff 8)"  "capped at 15"
assert_eq 15 "$(sd_next_backoff 15)" "stays at cap"

assert_eq disconnected "$(sd_classify_exit 0)"   "normal close = disconnected"
assert_eq disconnected "$(sd_classify_exit 1)"   "server disconnect (screen lock)"
assert_eq auth         "$(sd_classify_exit 134)" "logon failure"
assert_eq cert         "$(sd_classify_exit 143)" "fingerprint mismatch"
assert_eq unreachable  "$(sd_classify_exit 141)" "connection refused"
assert_eq disconnected "$(sd_classify_exit 137)" "killed/unknown = disconnected"
assert_eq disconnected "$(sd_classify_exit 147)" "session inhibited (host locked) = disconnected"

assert_eq 60   "$(sd_retry_delay auth 8)"         "auth retries every 60s"
assert_eq 60 "$(sd_retry_delay cert 2)"           "cert retried slowly"
assert_eq 3    "$(sd_retry_delay unreachable 8)"  "unreachable 3s"
assert_eq 8    "$(sd_retry_delay disconnected 8)" "disconnected uses backoff"

assert_contains "$(sd_message searching mydesktop)" "mydesktop.local" "searching names host"
assert_contains "$(sd_message cert mydesktop)" "certificate changed" "cert message"
assert_contains "$(sd_message auth mydesktop)" "Wrong RDP password" "auth message"
assert_contains "$(sd_message nonet x)" "No network" "no network message"

d=$(test_tmpdir)
SD_USER=olass SD_PASS=Abcdefghijklmnop SD_CERT_SHA256=$(printf 'a%.0s' $(seq 64))
a=$(sd_freerdp_args 192.168.1.x "$d")
assert_contains "$a" "/v:192.168.1.x" "address"
assert_contains "$a" "/cert:deny,fingerprint:sha256:aaaa" "pinned fingerprint, mismatch refused without asking"
assert_contains "$a" "/audio-mode:2" "no audio (echo seen with -sound only)"
assert_contains "$a" "/f" "fullscreen"
case $a in *rdpecam*) _t_ko "no camera without video device" ;; *) _t_ok ;; esac
: > "$d/video0"
assert_contains "$(sd_freerdp_args 192.168.1.x "$d")" "/dvc:rdpecam" "camera when /dev/video* exists"
# the whole argv, with fake credentials
FAKEFP=$(printf 'a%.0s' $(seq 64))
# one argument per line, as FreeRDP's /args-from:stdin reads them
assert_eq "/v:192.168.1.x /u:olass /p:Abcdefghijklmnop /cert:deny,fingerprint:sha256:$FAKEFP /f +gfx /gfx:AVC420 /audio-mode:2 -clipboard /dvc:rdpecam" \
    "$(sd_freerdp_args 192.168.1.x "$d" | paste -sd' ' -)" "full argv with a camera"
assert_eq 10 "$(sd_freerdp_args 192.168.1.x "$d" | wc -l | tr -d ' ')" "one argument per line"
rm "$d/video0"
assert_eq "/v:192.168.1.x /u:olass /p:Abcdefghijklmnop /cert:deny,fingerprint:sha256:$FAKEFP /f +gfx /gfx:AVC420 /audio-mode:2 -clipboard" \
    "$(sd_freerdp_args 192.168.1.x "$d" | paste -sd' ' -)" "full argv without a camera"

# sd_has_ipv4: any IPv4 address outside lo, link-local included (direct cable: no DHCP, no route)
ipb=$(test_tmpdir)
fakeip() { printf '#!/bin/sh\nprintf "%%s" "$IP_OUT"\n' > "$ipb/ip"; chmod +x "$ipb/ip"; }
fakeip
LO='1: lo    inet 127.0.0.1/8 scope host lo\       valid_lft forever preferred_lft forever
'
IP_OUT=$LO; export IP_OUT
assert_status 1 "only lo: no network" -- env PATH="$ipb:$PATH" sh -c '. "$1"; sd_has_ipv4' _ "$(dirname "$0")/../stick/files/sd-client-lib.sh"
IP_OUT="${LO}2: eth0    inet 169.254.7.8/16 brd 169.254.255.255 scope link eth0\       valid_lft forever preferred_lft forever
"
assert_status 0 "link-local only: network" -- env PATH="$ipb:$PATH" sh -c '. "$1"; sd_has_ipv4' _ "$(dirname "$0")/../stick/files/sd-client-lib.sh"
IP_OUT="${LO}3: wlan0    inet 192.168.1.20/24 brd 192.168.1.255 scope global wlan0\       valid_lft forever preferred_lft forever
"
assert_status 0 "dhcp address: network" -- env PATH="$ipb:$PATH" sh -c '. "$1"; sd_has_ipv4' _ "$(dirname "$0")/../stick/files/sd-client-lib.sh"
IP_OUT=""
assert_status 1 "no address at all: no network" -- env PATH="$ipb:$PATH" sh -c '. "$1"; sd_has_ipv4' _ "$(dirname "$0")/../stick/files/sd-client-lib.sh"
test_done
