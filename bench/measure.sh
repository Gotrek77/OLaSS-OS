#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Average CPU (% of one core) and final RSS of processes, by name, over SECONDS.
# Runs on the stick (busybox ash). Usage: measure.sh SECONDS NAME...
set -eu
PROC=${PROC:-/proc} HZ=${HZ:-100} SLEEP=${SLEEP:-sleep}
secs=$1; shift
pid_of() { for p in "$PROC"/[0-9]*; do [ "$(cat "$p/comm" 2>/dev/null)" = "$1" ] && { echo "${p##*/}"; return 0; }; done; return 1; }
# utime + stime: fields 14 and 15 of stat; the name in parentheses has no spaces for our processes
ticks() { awk '{ print $14 + $15 }' "$PROC/$1/stat"; }
pids= before=
for n; do p=$(pid_of "$n" || echo -); pids="$pids $p"; [ "$p" = - ] && before="$before 0" || before="$before $(ticks "$p")"; done
"$SLEEP" "$secs"
i=1
for n; do
    p=$(echo "$pids" | awk -v i="$i" '{ print $i }'); b=$(echo "$before" | awk -v i="$i" '{ print $i }'); i=$((i + 1))
    if [ "$p" = - ] || [ ! -r "$PROC/$p/stat" ]; then echo "$n absent"; continue; fi
    cpu=$(( ( $(ticks "$p") - b ) * 100 / (HZ * secs) ))
    rss=$(awk '/^VmRSS:/ { print $2 }' "$PROC/$p/status")
    echo "$n cpu_pct=$cpu rss_kb=$rss"
done
