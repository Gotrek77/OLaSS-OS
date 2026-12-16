# sd-client logic (sourced by sd-client and tests). POSIX sh / busybox ash.

# Print the value of KEY in FILE (last wins). Never evaluated by the shell.
sd_conf_get() { sed -n "s/^$2=//p" "$1" | tail -n 1; }

_sd_bad() { echo "Configurazione non valida: $1" >&2; return 1; }

sd_conf_load() {
    [ -r "$1" ] || { echo "Configurazione mancante: $1" >&2; return 1; }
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
