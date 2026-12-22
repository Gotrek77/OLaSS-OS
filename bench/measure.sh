#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Average CPU (% of one core) and final RSS of processes, by name, over SECONDS.
# Runs on the stick (busybox ash). Usage: measure.sh SECONDS NAME...
set -eu
PROC=${PROC:-/proc} HZ=${HZ:-100} SLEEP=${SLEEP:-sleep}
usage() { echo "usage: measure.sh SECONDS NAME... (SECONDS at least 1)" >&2; exit 2; }
[ $# -ge 2 ] || usage
secs=$1; shift
case $secs in ''|*[!0-9]*) usage ;; esac
[ "$secs" -ge 1 ] || usage
pid_of() { for p in "$PROC"/[0-9]*; do [ "$(cat "$p/comm" 2>/dev/null)" = "$1" ] && { echo "${p##*/}"; return 0; }; done; return 1; }
# utime + stime: fields 14 and 15 of stat; the name in parentheses has no spaces for our processes.
# A process can exit at any moment: every read prints nothing then, and the caller says absent.
ticks() { awk '{ print $14 + $15 }' "$PROC/$1/stat" 2>/dev/null || true; }
rss_of() { awk '/^VmRSS:/ { print $2 }' "$PROC/$1/status" 2>/dev/null || true; }
# one word per name, so the columns stay aligned: the pid and its ticks, or "-" for both
pids= before=
for n; do
    p=$(pid_of "$n" || echo -) t=
    [ "$p" = - ] || t=$(ticks "$p")
    [ -n "$t" ] || p=- t=-
    pids="$pids $p" before="$before $t"
done
"$SLEEP" "$secs"
i=1
for n; do
    p=$(echo "$pids" | awk -v i="$i" '{ print $i }'); b=$(echo "$before" | awk -v i="$i" '{ print $i }'); i=$((i + 1))
    t= rss=
    [ "$p" = - ] || { t=$(ticks "$p"); rss=$(rss_of "$p"); }
    if [ -z "$t" ] || [ -z "$rss" ]; then echo "$n absent"; continue; fi
    cpu=$(( (t - b) * 100 / (HZ * secs) ))
    echo "$n cpu_pct=$cpu rss_kb=$rss"
done
