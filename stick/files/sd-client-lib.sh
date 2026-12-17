# sd-client logic (sourced by sd-client and tests). POSIX sh / busybox ash.
# User-facing text goes through msg (lang/i18n.sh): the caller sources it first.

# Print the value of KEY in FILE (last wins). Never evaluated by the shell.
sd_conf_get() { sed -n "s/^$2=//p" "$1" | tail -n 1; }

_sd_bad() { msg conf_invalid "$1" >&2; return 1; }

sd_conf_load() {
    [ -r "$1" ] || { msg conf_missing "$1" >&2; return 1; }
    SD_HOST=$(sd_conf_get "$1" SD_HOST)
    SD_HOST_ADDR=$(sd_conf_get "$1" SD_HOST_ADDR)
    SD_USER=$(sd_conf_get "$1" SD_USER)
    SD_PASS=$(sd_conf_get "$1" SD_PASS)
    SD_CERT_SHA256=$(sd_conf_get "$1" SD_CERT_SHA256 | tr -d : | tr A-F a-f)
    case $SD_HOST in ''|*[!a-z0-9-]*) _sd_bad SD_HOST; return 1 ;; esac
    case $SD_HOST_ADDR in *[!0-9.]*) _sd_bad SD_HOST_ADDR; return 1 ;; esac
    case $SD_USER in ''|*[!a-z0-9_-]*) _sd_bad SD_USER; return 1 ;; esac
    case $SD_PASS in *[!A-Za-z0-9]*) _sd_bad SD_PASS; return 1 ;; esac
    [ "${#SD_PASS}" -ge 16 ] || { _sd_bad SD_PASS; return 1; }
    case $SD_CERT_SHA256 in *[!0-9a-f]*) _sd_bad SD_CERT_SHA256; return 1 ;; esac
    [ "${#SD_CERT_SHA256}" -eq 64 ] || { _sd_bad SD_CERT_SHA256; return 1; }
}

# Exit codes of FreeRDP 3.33.1 xfreerdp3, measured on the host 2026-12-16. On the stick (VM, Task 11)
# 134/143/141 and 1 for grd stopped were re-verified. 147 = session creation inhibited while the host
# is locked: like any other unlisted code it falls to "disconnected" (retry with backoff).
SD_RC_LOGON=134
SD_RC_CERT=143
SD_RC_REFUSED=141
SD_BACKOFF_MAX=15
SD_RETRY_AUTH=60
SD_RETRY_SHORT=3

# True if any interface but lo has an IPv4 address. Link-local counts: a direct cable has only
# 169.254.x.x (scope link) and no default route.
sd_has_ipv4() { ip -4 -o addr show 2>/dev/null | awk '$2 != "lo" { found = 1 } END { exit !found }'; }

sd_next_backoff() {
    _n=$(( $1 == 0 ? 2 : $1 * 2 ))
    [ "$_n" -gt "$SD_BACKOFF_MAX" ] && _n=$SD_BACKOFF_MAX
    echo "$_n"
}

sd_classify_exit() {
    case $1 in
        "$SD_RC_LOGON")   echo auth ;;
        "$SD_RC_CERT")    echo cert ;;
        "$SD_RC_REFUSED") echo unreachable ;;
        *)                echo disconnected ;;
    esac
}

sd_retry_delay() {
    case $1 in
        auth)        echo "$SD_RETRY_AUTH" ;;
        cert)        echo stop ;;
        unreachable) echo "$SD_RETRY_SHORT" ;;
        *)           echo "$2" ;;
    esac
}

# Status line for STATE (from sd_classify_exit, or nonet/searching/connecting/badconf); $2 = host name.
sd_message() {
    case $1 in
        nonet|searching|connecting|disconnected|unreachable|auth|cert|badconf) msg "client_$1" "$2" ;;
        *) echo "$1" ;;
    esac
}

# Args for FreeRDP. $2 = directory where video devices live (/dev in production).
# shortcut: password on the command line is visible in ps; the stick has a single local user.
sd_freerdp_args() {
    printf '%s ' "/v:$1" "/u:$SD_USER" "/p:$SD_PASS" \
        "/cert:fingerprint:sha256:$SD_CERT_SHA256" /f +gfx /gfx:AVC420 /audio-mode:2 -clipboard
    for _v in "$2"/video*; do [ -e "$_v" ] && { printf '%s ' /dvc:rdpecam; break; }; done
    echo
}
