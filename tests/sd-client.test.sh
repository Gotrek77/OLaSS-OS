#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
. "$(dirname "$0")/testlib.sh"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
d=$(test_tmpdir)
FP=$(printf 'b%.0s' $(seq 64))
printf 'SD_HOST=mydesktop\nSD_USER=u\nSD_PASS=Abcdefghijklmnop\nSD_CERT_SHA256=%s\n' "$FP" > "$d/sd.conf"
# fake FreeRDP: exits with the code in $d/rc, logs its args and what it reads on stdin
cat > "$d/freerdp" <<EOT
#!/bin/sh
echo "\$*" >> "$d/args"; cat > "$d/stdin"; exit \$(cat "$d/rc")
EOT
printf '#!/bin/sh\necho "$1" >> "%s/sleeps"\n' "$d" > "$d/sleep"
# 192.0.2.0/24 is reserved for documentation (RFC 5737): sd-client accepts only a numeric address.
printf '#!/bin/sh\necho 192.0.2.10\n' > "$d/resolve"
printf '#!/bin/sh\necho "$*" > "%s/log"\n' "$d" > "$d/logger"
printf '#!/bin/sh\n[ ! -e "%s/nonet" ]\n' "$d" > "$d/netcheck"
chmod +x "$d/freerdp" "$d/sleep" "$d/resolve" "$d/logger" "$d/netcheck"
run() { SD_CONF="$d/sd.conf" SD_STATUS_FILE="$d/status" SD_FREERDP="$d/freerdp" SD_NETCHECK="$d/netcheck" \
    SD_RESOLVE="$d/resolve" SD_SLEEP="$d/sleep" SD_LOGGER="$d/logger" SD_DEV_DIR="$d/dev" SD_MAX_ROUNDS=$1 \
    SD_LIB="$ROOT/stick/files/sd-client-lib.sh" sh "$ROOT/stick/files/sd-client"; }
mkdir "$d/dev"

echo 1 > "$d/rc"; : > "$d/sleeps"; run 3
assert_eq "2 4 8" "$(paste -sd' ' "$d/sleeps")" "server disconnects back off 2 4 8"
assert_contains "$(cat "$d/status")" "reconnecting" "status says reconnecting"
assert_contains "$(cat "$d/stdin")" "/v:192.0.2.10" "resolved address used"
# Everything goes on stdin, the password included: FreeRDP's command line is
# readable by anybody with ps.
assert_eq "/args-from:stdin" "$(sed -n 1p "$d/args")" "FreeRDP's command line holds only /args-from:stdin"
assert_contains "$(cat "$d/stdin")" "/p:Abcdefghijklmnop" "password given on stdin"

echo 134 > "$d/rc"; : > "$d/sleeps"; run 1
assert_eq 60 "$(cat "$d/sleeps")" "auth failure waits 60s"
assert_contains "$(cat "$d/status")" "Wrong RDP password" "auth message shown"
assert_eq "-t sd-client freerdp exit 134" "$(cat "$d/log")" "raw FreeRDP exit code logged"

# A certificate mismatch is retried slowly, not given up: anybody on the LAN
# can answer mDNS for the host once, and must not park the stick until reboot.
echo 143 > "$d/rc"; : > "$d/args"; : > "$d/sleeps"; run 3
assert_eq 3 "$(wc -l < "$d/args" | tr -d ' ')" "cert mismatch: FreeRDP retried every round"
assert_eq "60 60 60" "$(paste -sd' ' "$d/sleeps")" "cert mismatch retried every 60s"
assert_contains "$(cat "$d/status")" "certificate changed" "cert message shown"

printf '#!/bin/sh\nexit 0\n' > "$d/resolve"; : > "$d/args"; : > "$d/sleeps"; run 2
assert_eq 0 "$(wc -l < "$d/args" | tr -d ' ')" "no FreeRDP while host unresolved"
assert_eq "3 3" "$(paste -sd' ' "$d/sleeps")" "unresolved host retried every 3s"

printf '#!/bin/sh\necho "1.2.3.4;reboot"\n' > "$d/resolve"; : > "$d/args"; : > "$d/sleeps"; run 1
assert_eq 0 "$(wc -l < "$d/args" | tr -d ' ')" "garbage resolver output: FreeRDP not started"
assert_contains "$(cat "$d/status")" "Looking for" "garbage resolver output treated as unresolved"

# no IPv4 address outside lo: say so, never ask the resolver nor start FreeRDP
printf '#!/bin/sh\necho called >> "%s/resolved"; echo 192.0.2.10\n' "$d" > "$d/resolve"
: > "$d/nonet"; : > "$d/args"; : > "$d/sleeps"; : > "$d/resolved"; run 2
assert_eq 0 "$(wc -l < "$d/args" | tr -d ' ')" "no network: FreeRDP not started"
assert_eq 0 "$(wc -l < "$d/resolved" | tr -d ' ')" "no network: resolver not called"
assert_eq "3 3" "$(paste -sd' ' "$d/sleeps")" "no network retried every 3s"
assert_contains "$(cat "$d/status")" "No network" "no network message shown"
echo SD_HOST_ADDR=192.0.2.10 >> "$d/sd.conf"; : > "$d/args"; run 1
assert_eq 0 "$(wc -l < "$d/args" | tr -d ' ')" "no network: fixed address not tried either"
rm "$d/nonet"; echo 1 > "$d/rc"; run 1
assert_contains "$(cat "$d/stdin")" "/v:192.0.2.10" "network back: connects"

echo 'SD_HOST=bad host' > "$d/sd.conf"; run 1
assert_contains "$(cat "$d/status")" "Invalid stick configuration" "bad config shown, no crash"
# A stick for OpenDisplay only, on a boot where olass-client does not run.
printf 'SD_CLIENT=opendisplay\n' > "$d/sd.conf"; rm "$d/nonet"; : > "$d/args"; run 1
assert_eq 0 "$(wc -l < "$d/args" | tr -d ' ')" "no host: FreeRDP not started"
assert_contains "$(cat "$d/status")" "No usable screen" "no host: said on the screen"
test_done
