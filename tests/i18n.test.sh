#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
. "$(dirname "$0")/testlib.sh"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
. "$ROOT/lang/i18n.sh"
d=$(test_tmpdir)
keys() { sed -n 's/^\([a-z0-9_]*\)=.*/\1/p' "$1" | sort; }

# --- every catalog has exactly the keys of en.lang ----------------------------------------------
for f in "$ROOT"/lang/*.lang; do
    assert_eq "$(keys "$ROOT/lang/en.lang")" "$(keys "$f")" "${f##*/}: same keys as en.lang"
    assert_eq "" "$(sed -n 's/^\([a-z0-9_]*\)=.*/\1/p' "$f" | sort | uniq -d)" "${f##*/}: no duplicate keys"
    # every line is a comment, blank, or KEY=text
    assert_eq "" "$(grep -vnE '^(#.*|[a-z0-9_]+=.+|)$' "$f")" "${f##*/}: well-formed lines"
done
for l in en it; do sd_lang_list | grep -qx "$l" && _t_ok || _t_ko "$l installed"; done

# --- every key the code asks for exists in en.lang ----------------------------------------------
# `msg KEY`, `msg_n KEY`, `die KEY` and `unusable KEY` calls, plus sd_message's client_<state> keys.
used=$(cd "$ROOT" && grep -hoE '\b(msg|msg_n|die|unusable) [a-z][a-z0-9_]+' write-stick.sh host/*.sh stick/files/* \
           2>/dev/null | awk '{print $2}' | sort -u)
for k in $used $(for s in nonet searching connecting disconnected unreachable auth cert badconf noscreen od_unpaired od_waiting od_code; do echo "client_$s"; done); do
    grep -q "^$k=" "$ROOT/lang/en.lang" && _t_ok || _t_ko "key used in code but missing from en.lang: $k"
done
[ -n "$used" ] && _t_ok || _t_ko "found msg calls in the code"

# --- language choice ----------------------------------------------------------------------------
assert_eq it "$(sd_lang_pick it)" "explicit language"
assert_eq it "$(LANG=it_IT.UTF-8 sd_lang_pick '')" "locale used when SD_LANG is empty"
assert_eq it "$(LC_ALL=it_IT.UTF-8 LANG=en_US.UTF-8 sd_lang_pick '')" "LC_ALL wins over LANG"
assert_eq en "$(LC_ALL= LC_MESSAGES= LANG=C sd_lang_pick '')" "C locale: English"
assert_eq en "$(LC_ALL= LC_MESSAGES= LANG=xx_XX.UTF-8 sd_lang_pick zz)" "no catalog: English"
assert_eq en "$(LC_ALL= LC_MESSAGES= LANG= sd_lang_pick ../en)" "path in the code refused"
assert_status 1 "upper case code refused" -- sd_lang_valid IT
assert_status 1 "dotted code refused" -- sd_lang_valid ..

printf 'SD_HOST=h\nSD_LANG=en\nSD_LANG=it\n' > "$d/sd.conf"
assert_eq it "$(LANG=C sd_lang_from_conf "$d/sd.conf"; echo "$SD_LANG")" "sd.conf: last SD_LANG wins"
printf 'SD_LANG=../../etc/passwd\n' > "$d/bad.conf"
assert_eq en "$(LC_ALL= LC_MESSAGES= LANG=C sd_lang_from_conf "$d/bad.conf"; echo "$SD_LANG")" "sd.conf: bad code ignored"
assert_eq en "$(LC_ALL= LC_MESSAGES= LANG=C sd_lang_from_conf "$d/none"; echo "$SD_LANG")" "sd.conf missing: English"

# --- messages -----------------------------------------------------------------------------------
assert_eq "Connecting to mydesktop…" "$(SD_LANG=en msg client_connecting mydesktop)" "English with argument"
assert_eq "Connessione a mydesktop…" "$(SD_LANG=it msg client_connecting mydesktop)" "Italian with argument"
assert_eq "  allow 10.0.0.0/24@eth0? [y/N] " "$(SD_LANG=en msg_n hs_lan_ask 10.0.0.0/24@eth0)" "msg_n keeps the trailing space"
assert_eq "%d/%m/%Y, ore %H:%M" "$(SD_LANG=it msg ws_date_fmt)" "%% gives a literal %"
assert_eq b "$(SD_LANG=en msg hs_ufw_foreign 3389 b | sed -n 2p)" "\\n in a format is a new line"
assert_eq no_such_key "$(msg no_such_key)" "unknown key: the key itself"
# a key missing from the chosen catalog falls back to English
mkdir "$d/lang"; cp "$ROOT/lang/en.lang" "$d/lang/"; printf 'yes_letter=s\n' > "$d/lang/it.lang"
assert_eq "Starting…" "$(SD_LANG_DIR="$d/lang" SD_LANG=it msg status_starting)" "missing key: English text"
assert_eq s "$(SD_LANG_DIR="$d/lang" SD_LANG=it msg yes_letter)" "present key: catalog text"
test_done
