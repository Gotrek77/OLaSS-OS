# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# The logic of sd-client, kept apart so that tests can source it. POSIX sh,
# it runs under busybox ash on the stick. User-visible text goes through
# lang/i18n.sh, which the caller sources first.

# Print the value of KEY in FILE; when a key appears more than once, the
# last line wins. Values are only ever read as text, never evaluated: sd.conf
# lives on a FAT partition anybody can edit, so it is untrusted input.
sd_conf_get() { sed -n "s/^$2=//p" "$1" | tail -n 1; }

_sd_bad() { msg conf_invalid "$1" >&2; return 1; }

# Load sd.conf into SD_HOST, SD_HOST_ADDR, SD_USER, SD_PASS, SD_CERT_SHA256
# and SD_CLIENT, and fail naming the first invalid key. Every value ends up
# on FreeRDP's command line, so each one is checked against the small
# character set it can legitimately use: no spaces, no quotes, no shell
# metacharacters can get through. SD_HOST_ADDR is optional and skips mDNS
# (test-vm.sh uses it). The fingerprint is accepted in the colon-separated
# upper case form openssl prints, and normalised. SD_CLIENT (freerdp, the
# default, olass or opendisplay) is the client sd-session starts. With
# opendisplay the host's keys may all be missing: SD_HOST is then empty, and
# there is no FreeRDP to fall back to.
sd_conf_load() {
    [ -r "$1" ] || { msg conf_missing "$1" >&2; return 1; }
    SD_HOST=$(sd_conf_get "$1" SD_HOST)
    SD_HOST_ADDR=$(sd_conf_get "$1" SD_HOST_ADDR)
    SD_USER=$(sd_conf_get "$1" SD_USER)
    SD_PASS=$(sd_conf_get "$1" SD_PASS)
    SD_CERT_SHA256=$(sd_conf_get "$1" SD_CERT_SHA256 | tr -d : | tr A-F a-f)
    SD_CLIENT=$(sd_conf_get "$1" SD_CLIENT)
    case ${SD_CLIENT:=freerdp} in freerdp|olass|opendisplay) ;; *) _sd_bad SD_CLIENT; return 1 ;; esac
    [ "$SD_CLIENT$SD_HOST$SD_USER$SD_PASS$SD_CERT_SHA256" != opendisplay ] || return 0
    case $SD_HOST in ''|*[!a-z0-9-]*) _sd_bad SD_HOST; return 1 ;; esac
    case $SD_HOST_ADDR in *[!0-9.]*) _sd_bad SD_HOST_ADDR; return 1 ;; esac
    case $SD_USER in ''|*[!a-z0-9_-]*) _sd_bad SD_USER; return 1 ;; esac
    case $SD_PASS in *[!A-Za-z0-9]*) _sd_bad SD_PASS; return 1 ;; esac
    [ "${#SD_PASS}" -ge 16 ] || { _sd_bad SD_PASS; return 1; }
    case $SD_CERT_SHA256 in *[!0-9a-f]*) _sd_bad SD_CERT_SHA256; return 1 ;; esac
    [ "${#SD_CERT_SHA256}" -eq 64 ] || { _sd_bad SD_CERT_SHA256; return 1; }
}

# Exit codes of xfreerdp3 3.33.1. They were measured against
# gnome-remote-desktop on 2026-12-16, and 134, 143, 141 and the code for a
# stopped grd were checked again from the stick in a VM. They may change
# with FreeRDP: measure them again when updating it. Note that 147 (session refused while the host screen is locked) is
# deliberately not listed: like any unknown code it means "disconnected",
# and we retry with backoff until the user unlocks.
SD_RC_LOGON=134
SD_RC_CERT=143
SD_RC_REFUSED=141
SD_BACKOFF_MAX=15
SD_RETRY_AUTH=60
SD_RETRY_SHORT=3

# True if any interface but lo has an IPv4 address. A link-local address
# counts: a direct cable has only 169.254.x.x (scope link) and no default
# route, so checking for a route would wrongly report "no network".
sd_has_ipv4() { ip -4 -o addr show 2>/dev/null | awk '$2 != "lo" { found = 1 } END { exit !found }'; }

# Next backoff delay in seconds: 2, 4, 8, then capped at SD_BACKOFF_MAX.
sd_next_backoff() {
    _n=$(( $1 == 0 ? 2 : $1 * 2 ))
    [ "$_n" -gt "$SD_BACKOFF_MAX" ] && _n=$SD_BACKOFF_MAX
    echo "$_n"
}

# Map a FreeRDP exit code to a state: auth, cert, unreachable or
# disconnected.
sd_classify_exit() {
    case $1 in
        "$SD_RC_LOGON")   echo auth ;;
        "$SD_RC_CERT")    echo cert ;;
        "$SD_RC_REFUSED") echo unreachable ;;
        *)                echo disconnected ;;
    esac
}

# Seconds to wait before retrying from STATE, given the current BACKOFF. A
# wrong password will not fix itself (it takes a new stick), so it
# is retried only slowly. A wrong certificate is retried slowly too, never
# given up: it may be somebody on the LAN answering mDNS for the host, and
# stopping would let one forged answer park the stick until reboot. The pin
# still holds, so the password is never sent to the impostor.
sd_retry_delay() {
    case $1 in
        auth|cert)   echo "$SD_RETRY_AUTH" ;;
        unreachable) echo "$SD_RETRY_SHORT" ;;
        *)           echo "$2" ;;
    esac
}

# Print the status line for STATE (from sd_classify_exit, or nonet,
# searching, connecting, badconf, noscreen); $2 is the host name. An unknown state is
# printed as is: better a cryptic word on screen than a blank one.
sd_message() {
    case $1 in
        nonet|searching|connecting|disconnected|unreachable|auth|cert|badconf|noscreen) msg "client_$1" "$2" ;;
        *) echo "$1" ;;
    esac
}

# Print FreeRDP's arguments, one per line, for host address $1; $2 is
# where video devices live (/dev on the stick). A webcam, if present, is
# offered to the host through the rdpecam channel.
#
# The certificate is pinned by fingerprint, which is what makes mDNS safe to
# use: anybody on the LAN can answer for <host>.local, but FreeRDP checks the
# fingerprint during the TLS handshake and quits (exit 143) before it sends
# the password.
#
# They go to FreeRDP on stdin (/args-from:stdin), never on its command line,
# where anybody could read the password with ps. Every value was validated
# by sd_conf_load, so none holds a newline that could split a line in two.
# With stdin a pipe, FreeRDP would wait forever on its "trust this
# certificate?" question after a mismatch: "deny" makes it refuse and exit
# 143 at once, as it used to with stdin on /dev/null.
sd_freerdp_args() {
    printf '%s\n' "/v:$1" "/u:$SD_USER" "/p:$SD_PASS" \
        "/cert:deny,fingerprint:sha256:$SD_CERT_SHA256" /f +gfx /gfx:AVC420 /audio-mode:2 -clipboard
    for _v in "$2"/video*; do [ -e "$_v" ] && { echo /dvc:rdpecam; break; }; done
}
