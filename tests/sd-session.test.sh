#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# sd-session picks the client: olass-client when sd.conf asks for it (not in
# safe mode), else, or when olass-client finds no DRM/KMS, cage with FreeRDP.
. "$(dirname "$0")/testlib.sh"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
d=$(test_tmpdir)
mkdir "$d/bin"
# Fake olass-client: logs its arguments and exits with the next code in $d/rcs.
cat > "$d/olass" <<EOT
#!/bin/sh
echo "\$*" >> "$d/olass.log"
rc=\$(head -n 1 "$d/rcs"); sed -i 1d "$d/rcs"; exit \$rc
EOT
# Fake cage: logs its arguments and the renderer it was given.
printf '#!/bin/sh\necho "${WLR_RENDERER:-} $*" > "%s/cage.log"\n' "$d" > "$d/cage"
# The restart loop sleeps between runs: record it instead of waiting.
printf '#!/bin/sh\necho "$*" >> "%s/sleeps"\n' "$d" > "$d/bin/sleep"
chmod +x "$d/olass" "$d/cage" "$d/bin/sleep"
run() {   # run CMDLINE SD_CLIENT_LINE EXIT_CODES...
    printf '%s\n' "$1" > "$d/cmdline"; printf 'SD_HOST=pc\n%s\n' "$2" > "$d/sd.conf"; shift 2
    printf '%s\n' "$@" > "$d/rcs"; rm -f "$d/olass.log" "$d/cage.log" "$d/sleeps"
    PATH="$d/bin:$PATH" SD_CMDLINE="$d/cmdline" SD_CONF="$d/sd.conf" SD_OLASS="$d/olass" SD_CAGE="$d/cage" \
        XDG_RUNTIME_DIR="$d" sh "$ROOT/stick/files/sd-session"
}
log() { cat "$d/$1" 2>/dev/null; }

run quiet SD_CLIENT=olass 3
assert_eq "run --conf $d/sd.conf" "$(log olass.log)" "SD_CLIENT=olass starts olass-client with the config"
assert_contains "$(log cage.log)" "sd-client" "olass exiting 3 (no DRM/KMS) falls back to cage"

run quiet SD_CLIENT=olass 1 3
assert_eq 2 "$(log olass.log | wc -l | tr -d ' ')" "olass-client restarted after it died"
assert_eq 3 "$(log sleeps)" "restarted after 3 s"

run "quiet sd.safe" SD_CLIENT=olass 3
assert_eq "" "$(log olass.log)" "sd.safe: olass-client not started"
assert_contains "$(log cage.log)" "pixman" "sd.safe: cage with the CPU renderer"

run quiet "" 3
assert_eq "" "$(log olass.log)" "SD_CLIENT absent: olass-client not started"
assert_contains "$(log cage.log)" "sd-client" "SD_CLIENT absent: cage runs sd-client"

run quiet SD_CLIENT=freerdp 3
assert_eq "" "$(log olass.log)" "SD_CLIENT=freerdp: olass-client not started"

run "quiet sd.debug" "" 3
assert_contains "$(log cage.log)" " -s --" "sd.debug: VT switching allowed"
test_done
