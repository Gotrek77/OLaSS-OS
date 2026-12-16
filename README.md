# SecondDisplayOS

Una chiavetta USB avviabile (Alpine diskless) che trasforma un portatile vecchio nel **secondo schermo**
di un portatile GNOME (Wayland), come un monitor HDMI:

- accendi il portatile vecchio dalla chiavetta → sull'host compare un nuovo monitor alla risoluzione
  del suo pannello;
- lo spegni o lo scolleghi → il monitor sparisce e GNOME riporta le finestre sullo schermo principale;
- se il portatile vecchio ha una webcam, l'host la vede come seconda camera.

Funziona con `gnome-remote-desktop` (RDP, modalità `extend`) sull'host e FreeRDP sulla chiavetta.
Solo visione: tastiera e touchpad del portatile vecchio sono ignorati. Niente audio. Niente SSH.

## Requisiti dell'host

- GNOME su Wayland con `gnome-remote-desktop` (`grdctl`), NetworkManager (`nmcli`), `openssl`.
- `ufw` attivo con policy `deny (incoming)` (`host-setup.sh` si ferma se non lo è).
- Nome host di sole lettere minuscole, cifre e `-` (es. `mydesktop`): la chiavetta lo cerca come
  `<nomehost>.local` via mDNS (avahi), quindi mDNS deve funzionare sulla rete.
- Per costruire l'immagine: QEMU/KVM (le build girano in una VM Alpine usa-e-getta).

## 1. Configurare l'host (una volta)

```sh
sh host/host-setup.sh --lan 192.168.1.0/24@wlan0 [--lan CIDR@IFACE ...]
```

Da utente normale: chiede la password sudo quando serve. Senza `--lan` propone le sottoreti attuali e
chiede quali consentire.

- Abilita grd in modalità `extend`, view-only, con certificato TLS proprio e password casuale di
  32 caratteri; apre la porta 3389 in `ufw` solo dalle LAN indicate.
- Il cavo diretto (link-local `169.254.0.0/16`) è consentito in automatico sulle interfacce via cavo.
- Scrive `~/.config/seconddisplay/sd.conf` (permessi 600): host, utente, password, impronta del
  certificato. È il file che finisce sulla chiavetta.
- Rilanciarlo **sostituisce** le LAN consentite: indica di nuovo tutte quelle che vuoi.
- `--dry-run` mostra cosa farebbe senza toccare nulla.
- `--rotate` genera nuovo certificato e nuova password (es. chiavetta persa): poi **riscrivi la
  chiavetta**, quella vecchia non si collega più.

Rischio residuo accettato: una rete pubblica che usa la stessa sottorete di una LAN consentita, sulla
stessa interfaccia, raggiunge la porta 3389. Restano a protezione il certificato fissato, la password
casuale di 32 caratteri e la modalità view-only.

## 2. Costruire l'immagine

```sh
./build-freerdp.sh   # una volta: FreeRDP personalizzato (FFmpeg/VAAPI, webcam) → build/repo/
./build-stick.sh     # → build/seconddisplay.img
```

Entrambi avviano una VM Alpine usa-e-getta in QEMU/KVM; non scrivono mai su un disco reale.

## 3. Scrivere la chiavetta

```sh
sudo ./write-stick.sh            # l'unica chiavetta USB collegata
sudo ./write-stick.sh /dev/sdX   # se ce n'è più di una
```

(Lanciato senza `sudo` si rilancia da solo con `sudo`.)

- Accetta solo dischi USB interi fino a 300 GB, non montati dal sistema.
- Chiede nome e password del wifi; nome vuoto = solo cavo.
- Mostra modello, dimensione e numero di serie, poi chiede di scrivere `SCRIVI` per confermare.
  **Tutto il contenuto della chiavetta viene cancellato.**
- Scrive l'immagine più `sd.conf` (host + wifi), rilegge per controllo ed espelle la chiavetta.

Da rifare dopo ogni `host-setup.sh --rotate`, dopo un cambio di wifi o di nome host.

## 4. Usarla

Avvia il portatile vecchio dalla chiavetta. Menu di boot (3 s):

| Voce | Quando |
|---|---|
| **SecondDisplay** (predefinita) | uso normale |
| **Grafica sicura** (`nomodeset sd.safe`) | schermo nero o grafica rotta: rendering software (`pixman`) |
| **Debug** (`sd.debug`) | console root su tty1 per capire cosa non va (log in `/var/log/messages`) |

Rete: prima l'ethernet (DHCP; senza DHCP, link-local con `zcip` per il cavo diretto), il wifi solo se
il cavo non ha collegamento. Poi la chiavetta cerca `<nomehost>.local` e si collega da sola.

### Messaggi sullo schermo della chiavetta

| Messaggio | Significato | Cosa fare |
|---|---|---|
| Nessuna rete — collega il cavo o controlla il wifi | nessun collegamento | collega il cavo o controlla SSID/password del wifi (riscrivi la chiavetta). Riprova da sola ogni 3 s |
| Cerco *host*.local… | rete ok, l'host non risponde via mDNS | host acceso e sulla stessa rete? avahi attivo sull'host? Riprova ogni 3 s |
| Connessione a *host*… | trovato, collegamento RDP in corso | attendi |
| Host bloccato o disconnesso — riconnessione… | sessione caduta, schermo dell'host bloccato o grd fermo | sblocca l'host: si ricollega da sola (attese 2 → 4 → 8 → 15 s) |
| Host *host* non raggiungibile — riprovo… | connessione rifiutata | la LAN è tra quelle consentite in `host-setup.sh`? grd attivo? Riprova ogni 3 s |
| Password RDP errata — riscrivi la chiavetta | credenziali cambiate sull'host | riscrivi la chiavetta con `write-stick.sh`. Riprova ogni 60 s |
| Certificato host cambiato — riscrivi la chiavetta | l'host non ha il certificato atteso (rotazione, o un host diverso) | **si ferma**: riscrivi la chiavetta e riavvia |
| Configurazione della chiavetta non valida — riscrivila | `sd.conf` mancante o malformato | rilancia `host-setup.sh` se serve, poi riscrivi la chiavetta |

## Test

```sh
sh tests/run.sh          # unitari, nessuna dipendenza
sh test-vm.sh [--keep]   # integrazione: immagine in QEMU contro il grd reale dell'host
```

`test-vm.sh` richiede `host-setup.sh` già fatto e una sessione GNOME attiva; ferma e riavvia
`gnome-remote-desktop`. Non bloccare lo schermo durante le verifiche. Con `--keep` la VM resta
collegata fino a Invio, per le verifiche manuali.

## Da verificare su hardware reale

Checklist completa in [docs/hardware-checklist.md](docs/hardware-checklist.md). Punti noti da osservare:

- l'audio deve restare solo sull'host (nessuna eco);
- su alcuni avvii a freddo il boot può restare fermo ~2 minuti su "Waiting for uevents";
- webcam del portatile vecchio visibile sull'host;
- blocco dell'host → "Host bloccato o disconnesso", riconnessione dopo lo sblocco.

## Struttura

- `host/` — configurazione dell'host
- `stick/` — contenuto della chiavetta (apkovl, `sd-client`, rete, voci di boot)
- `tests/` — test unitari in shell
- `docs/superpowers/` — spec e piano di sviluppo
