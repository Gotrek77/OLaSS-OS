#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
. "$(dirname "$0")/testlib.sh"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
d=$(test_tmpdir)
# fake /proc: pid 42 is "xfreerdp3"; utime+stime grow by 150 ticks during the run
mkdir -p "$d/proc/42"
echo xfreerdp3 > "$d/proc/42/comm"
printf 'Name:\txfreerdp3\nVmRSS:\t  123456 kB\n' > "$d/proc/42/status"
stat_line() { echo "42 (xfreerdp3) S 1 1 1 0 -1 0 0 0 0 0 $1 $2 0 0 20 0 1 0 0 0 0"; }
stat_line 100 50 > "$d/proc/42/stat"
# the fake sleep moves the counters forward, as time would
printf '#!/bin/sh\necho "42 (xfreerdp3) S 1 1 1 0 -1 0 0 0 0 0 200 100 0 0 20 0 1 0 0 0 0" > "%s/proc/42/stat"\n' "$d" > "$d/sleep"
chmod +x "$d/sleep"
out=$(PROC="$d/proc" SLEEP="$d/sleep" sh "$ROOT/bench/measure.sh" 10 xfreerdp3)
assert_eq "xfreerdp3 cpu_pct=15 rss_kb=123456" "$out" "150 ticks in 10 s at HZ=100 = 15%"
out=$(PROC="$d/proc" SLEEP="$d/sleep" sh "$ROOT/bench/measure.sh" 10 nothere)
assert_eq "nothere absent" "$out" "missing process reported"
test_done
