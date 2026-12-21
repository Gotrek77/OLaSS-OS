#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# sd-notice must not pop the note up before FreeRDP's window is on screen:
# the window would cover it a moment later. Driven with a fake pgrep that
# replays a list of FreeRDP pids, one per poll, and a fake foot.
. "$(dirname "$0")/testlib.sh"
N="$(cd "$(dirname "$0")/.." && pwd)/stick/files/sd-notice"

# run_notice DIR PIDS...: one pid (or "-" for none) per poll; then none forever.
run_notice() {
    _d=$1; shift
    printf '%s\n' "$@" > "$_d/pids"
    mkdir -p "$_d/bin"
    cat > "$_d/bin/pgrep" <<EOF
#!/bin/sh
echo x >> "$_d/polls"
[ -n "\${DROP_NOTE_AT:-}" ] && [ "\$(wc -l < "$_d/polls")" -ge "\$DROP_NOTE_AT" ] && rm -f "$_d/note"
p=\$(sed -n 1p "$_d/pids"); sed -i 1d "$_d/pids"
[ -n "\$p" ] && [ "\$p" != - ] && echo "\$p"
true
EOF
    printf '#!/bin/sh\necho shown >> "%s/foot"\n' "$_d" > "$_d/bin/foot"
    chmod +x "$_d/bin/pgrep" "$_d/bin/foot"
    PATH="$_d/bin:$PATH" SD_NOTE_FILE="$_d/note" SD_SLEEP=true SD_FOOT=foot \
        timeout 3 sh "$N"
}
polls() { wc -l < "$1/polls" | tr -d ' '; }

# A failed attempt (pid 10, 3 polls) does not count; pid 20 must last 15 s:
# seen once, then 8 more polls of 2 s. Shown once, right then.
d=$(test_tmpdir); echo "you can remove the stick" > "$d/note"
run_notice "$d" - - 10 10 10 20 20 20 20 20 20 20 20 20 20 20
assert_eq shown "$(cat "$d/foot" 2>/dev/null)" "note shown once FreeRDP stays up"
assert_eq 14 "$(polls "$d")" "shown only after FreeRDP lasted 15 s"

# FreeRDP never stays up (host off): no popup; sd-status shows the note.
d=$(test_tmpdir); echo note > "$d/note"
run_notice "$d" 10 10 - 11 11 -
assert_eq "" "$(cat "$d/foot" 2>/dev/null)" "no popup while FreeRDP keeps failing"

# The stick is pulled out while we wait: sd-toram deletes the note.
d=$(test_tmpdir); echo note > "$d/note"
DROP_NOTE_AT=2 run_notice "$d" 20 20 20 20 20 20 20 20 20 20
assert_eq "" "$(cat "$d/foot" 2>/dev/null)" "no popup once the note is gone"
test_done
