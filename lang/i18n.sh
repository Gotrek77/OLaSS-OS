# User-facing messages (sourced). POSIX sh / busybox ash.
# Code prints text for the user only through `msg KEY [ARGS...]`. The text lives in $SD_LANG_DIR/<code>.lang,
# one `KEY=printf format` per line (%s = next argument, %% = a literal %, \n = new line).
# Adding a language = adding <code>.lang with the same keys as en.lang (tests/i18n.test.sh checks it).
#
# Language: SD_LANG (environment or sd.conf, see sd_lang_from_conf) if a catalog exists for it, else the
# locale (LC_ALL, LC_MESSAGES, LANG), else English. A key missing from that catalog falls back to English,
# then to the key itself: never an empty message.
SD_LANG_DIR=${SD_LANG_DIR:-/usr/lib/seconddisplay/lang}
SD_LANG_FALLBACK=en

# True if CODE names an installed catalog. Two lowercase letters only: it becomes part of a path.
sd_lang_valid() { case $1 in [a-z][a-z]) [ -r "$SD_LANG_DIR/$1.lang" ] ;; *) return 1 ;; esac; }

# Print the language to use for CODE (may be empty): see the header.
sd_lang_pick() {
    for _l in "${1:-}" "${LC_ALL:-}" "${LC_MESSAGES:-}" "${LANG:-}"; do
        _l=${_l%%[_.@]*}   # it_IT.UTF-8 -> it
        sd_lang_valid "$_l" && { echo "$_l"; return 0; }
    done
    echo "$SD_LANG_FALLBACK"
}

# Print the installed language codes, one per line.
sd_lang_list() { for _f in "$SD_LANG_DIR"/*.lang; do _f=${_f##*/}; sd_lang_valid "${_f%.lang}" && echo "${_f%.lang}"; done; }

# Use the SD_LANG= line of FILE (the stick's sd.conf) if it names an installed catalog; otherwise keep the
# language already picked (environment, locale, English).
sd_lang_from_conf() {
    _c=$(sed -n 's/^SD_LANG=//p' "$1" 2>/dev/null | tail -n 1)
    if sd_lang_valid "$_c"; then SD_LANG=$_c; fi
}

# Print the format of KEY in catalog CODE; fail if there is none. Keys are [a-z0-9_]: safe in the regex.
_sd_fmt() {
    _v=$(sed -n "s/^$2=//p" "$SD_LANG_DIR/$1.lang" 2>/dev/null | tail -n 1)
    [ -n "$_v" ] && printf '%s' "$_v"
}

# msg KEY [ARGS...]: print the message and a new line. msg_n: same, without the new line (prompts).
msg_n() {
    _k=$1; shift
    _f=$(_sd_fmt "$SD_LANG" "$_k") || _f=$(_sd_fmt "$SD_LANG_FALLBACK" "$_k") || _f=$_k
    # shellcheck disable=SC2059  # the format comes from our own catalogs
    printf "$_f" "$@"
}
msg() { msg_n "$@"; echo; }

SD_LANG=$(sd_lang_pick "${SD_LANG:-}")
