#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# sd-power runs as root on words written by the display user: only two are known.
. "$(dirname "$0")/testlib.sh"
P="$(cd "$(dirname "$0")/.." && pwd)/stick/files/sd-power"
d=$(mktemp -d); trap 'rm -rf "$d"' EXIT
mkdir "$d/bin"
for c in poweroff reboot logger; do printf '#!/bin/sh\n[ %s = logger ] || echo %s >> "%s/done"\n' "$c" "$c" "$d" > "$d/bin/$c"; done
# sleep: three rounds, then the end.
printf '#!/bin/sh\necho x >> "%s/n"; [ "$(wc -l < "%s/n")" -le 3 ]\n' "$d" "$d" > "$d/bin/sleep"
chmod +x "$d/bin/"*
run() { rm -f "$d/done" "$d/n"; PATH="$d/bin:$PATH" SD_POWER_FILE="$d/power" timeout 5 sh "$P"; cat "$d/done" 2>/dev/null; }

assert_eq "" "$(run)" "nothing asked, nothing done"
for w in poweroff reboot; do
    printf %s "$w" > "$d/power"
    assert_eq "$w" "$(run)" "$w"
    assert_status 1 "$w: asked once" -- test -e "$d/power"
done
for w in halt 'reboot; poweroff' '$(poweroff)' ''; do
    printf %s "$w" > "$d/power"
    assert_eq "" "$(run)" "refused: $w"
done
test_done
