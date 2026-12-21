# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# User-facing messages. Sourced by every script that talks to a human, both
# on the host (bash) and on the stick (busybox ash), so it must stay POSIX.
#
# The idea is simple: code never contains user-visible text. It calls
# `msg KEY [ARGS...]`, and the text is looked up in $SD_LANG_DIR/<code>.lang,
# a plain file with one `KEY=printf format` per line: %s is the next argument,
# %% is a literal percent sign, \n is a new line. Adding a language is just
# adding a <code>.lang file with the same keys as en.lang; tests/i18n.test.sh
# makes sure no key is missing.
#
# The language is chosen in this order: SD_LANG (from the environment, or
# from the stick's sd.conf via sd_lang_from_conf) if we have a catalog for
# it, then the locale (LC_ALL, LC_MESSAGES, LANG), then English. A key that is
# missing from the chosen catalog falls back to English, and then to the key
# name itself: a message can be ugly, but it is never empty.
SD_LANG_DIR=${SD_LANG_DIR:-/usr/lib/olass/lang}
SD_LANG_FALLBACK=en

# Return true if CODE names an installed catalog. The code ends up in a file
# path, so we accept two lowercase letters and nothing else: this is what
# makes "../../etc/passwd" or similar impossible.
sd_lang_valid() { case $1 in [a-z][a-z]) [ -r "$SD_LANG_DIR/$1.lang" ] ;; *) return 1 ;; esac; }

# Print the language to use, given CODE (possibly empty) as the first choice.
# Locale names like it_IT.UTF-8 or de@euro are cut down to their language.
sd_lang_pick() {
    for _l in "${1:-}" "${LC_ALL:-}" "${LC_MESSAGES:-}" "${LANG:-}"; do
        _l=${_l%%[_.@]*}
        sd_lang_valid "$_l" && { echo "$_l"; return 0; }
    done
    echo "$SD_LANG_FALLBACK"
}

# Print the installed language codes, one per line.
sd_lang_list() { for _f in "$SD_LANG_DIR"/*.lang; do _f=${_f##*/}; sd_lang_valid "${_f%.lang}" && echo "${_f%.lang}"; done; }

# Switch to the language stored in FILE (the stick's sd.conf, SD_LANG=xx).
# Note that a missing file or an unknown code changes nothing: we keep the
# language already picked, because a bad config must not make the screen
# that reports the bad config unreadable.
sd_lang_from_conf() {
    _c=$(sed -n 's/^SD_LANG=//p' "$1" 2>/dev/null | tail -n 1)
    if sd_lang_valid "$_c"; then SD_LANG=$_c; fi
}

# Print the format string of KEY in catalog CODE, or fail if there is none.
# KEY is interpolated into a sed regex, which is fine only because keys are
# always literal [a-z0-9_] names written in our own code.
_sd_fmt() {
    _v=$(sed -n "s/^$2=//p" "$SD_LANG_DIR/$1.lang" 2>/dev/null | tail -n 1)
    [ -n "$_v" ] && printf '%s' "$_v"
}

# Print the message for KEY formatted with ARGS. msg_n leaves the cursor on
# the same line (prompts), msg adds the new line.
msg_n() {
    _k=$1; shift
    _f=$(_sd_fmt "$SD_LANG" "$_k") || _f=$(_sd_fmt "$SD_LANG_FALLBACK" "$_k") || _f=$_k
    # The format is not user input: it comes from our own catalogs, which are
    # installed by root on the stick and live next to the scripts on the host.
    # shellcheck disable=SC2059
    printf "$_f" "$@"
}
msg() { msg_n "$@"; echo; }

SD_LANG=$(sd_lang_pick "${SD_LANG:-}")
