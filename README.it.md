[English](README.md) · **Italiano**

# OLaSS-OS

**Old Laptop as Second Screen.**

Una chiavetta USB avviabile (Alpine diskless) che trasforma un portatile vecchio nel **secondo schermo**
di un portatile GNOME (Wayland), come un monitor HDMI:

- accendi il portatile vecchio dalla chiavetta → sull'host compare un nuovo monitor alla risoluzione
  del suo pannello;
- lo spegni o lo scolleghi → il monitor sparisce e GNOME riporta le finestre sullo schermo principale;
- se il portatile vecchio ha una webcam, l'host la vede come seconda camera.

Funziona con `gnome-remote-desktop` (RDP, modalità `extend`) sull'host e FreeRDP sulla chiavetta.
Solo visione: tastiera e touchpad del portatile vecchio sono ignorati. Niente audio. Niente SSH (tranne
all'avvio Debug, vedi sotto).

## Versione 2.0, in sviluppo

Questo branch (`feature/v2-rust-client`) è il lavoro verso la 2.0.0. **Non è rilasciata**: l'ultima
release è quella in [Releases](https://github.com/Gotrek77/OLaSS-OS/releases), ed è descritta in `main`.

La novità è il programma che mostra l'immagine sul portatile vecchio. Ora la chiavetta contiene tre modi
di farlo, da scegliere quando la si scrive (`--client`, vedi il [passo 3](#3-scrivere-la-chiavetta)):

| `--client` | Programma sul portatile | Lato computer | Stato |
|---|---|---|---|
| `freerdp` (predefinito) | FreeRDP | GNOME Remote Desktop | come nelle versioni rilasciate |
| `olass` | `olass-client`, nostro, in Rust | GNOME Remote Desktop | funziona; provato su un portatile e in VM |
| `opendisplay` | sempre `olass-client` | `od-sender`, la nostra copia modificata di [OpenDisplay](https://github.com/peetzweg/opendisplay) | funziona su GNOME con un portatile vero. **Il lato computer non è ancora pubblicato**, quindi oggi può usarlo solo l'autore |

Con `opendisplay` il portatile si abbina con un codice di sei cifre, tutto viaggia cifrato, un computer
può usare più portatili, e può usarne la webcam e spegnerli. È la strada su cui verrà costruita la
2.0.0; i computer Windows e macOS sono previsti e non ancora iniziati.

## Documentazione

- [Usarlo con OpenDisplay](docs/opendisplay.it.md): abbinamento, finestra sul computer, webcam, problemi
- [Architettura](docs/architecture.it.md): le parti della chiavetta e come lavorano insieme
- [Protocollo](docs/protocol.it.md): abbinamento, cifratura e canale della webcam, byte per byte
- [Sviluppo](docs/development.it.md): costruire, provare, misurare, e come si tengono questi documenti
- [Checklist hardware](docs/hardware-checklist.it.md): cosa è stato provato su portatili veri
- Relazioni tecniche: [prestazioni](docs/reports/performance.it.md), [perché OpenDisplay](docs/reports/opendisplay.it.md),
  [webcam](docs/reports/webcam.it.md), [sicurezza](docs/reports/security.it.md)

Il resto di questa pagina riguarda GNOME Remote Desktop (`freerdp` e `olass`), salvo dove è scritto altro.

## Requisiti dell'host

- GNOME 51 o successivo su Wayland, con `gnome-remote-desktop` 51 (`grdctl`), NetworkManager (`nmcli`),
  `openssl`. Provato con GNOME 51.2 e `gnome-remote-desktop` 51.1; versioni precedenti potrebbero
  funzionare ma non sono state provate.
- `ufw` attivo con policy `deny (incoming)` (`host-setup.sh` si ferma se non lo è).
- Nome host di sole lettere minuscole, cifre e `-` (es. `mydesktop`): la chiavetta lo cerca come
  `<nomehost>.local` via mDNS (avahi), quindi mDNS deve funzionare sulla rete.
- Per costruire e scrivere: un PC x86_64 con KVM (le build girano in una VM Alpine usa-e-getta), QEMU,
  `mtools`, `e2fsprogs` (`debugfs`), `curl`, `gnupg` (`gpgv` controlla la firma dell'ISO di Alpine),
  `openssl`, `dosfstools`, `tar` GNU. Per `test-vm.sh`: QEMU, `socat`, `mtools`, `gdbus` (GLib);
  `edk2-ovmf` facoltativo (solo per provare l'avvio UEFI a mano).
- Non serve raccoglierli a mano: `build-freerdp.sh`, `build-stick.sh`, `test-vm.sh` e `write-stick.sh`
  controllano all'avvio ciò che serve e stampano il comando di installazione per la tua distribuzione
  (Debian/Ubuntu, Fedora/RHEL, Arch, openSUSE e derivate). Senza KVM dicono perché. I nomi dei pacchetti
  sono verificati su Debian, Ubuntu, Fedora, Arch e openSUSE; la build completa è stata eseguita solo su una distribuzione basata
  su Arch (CachyOS).

## 1. Configurare l'host (una volta)

Non serve per una chiavetta scritta con `--client opendisplay`.

```sh
sh host/host-setup.sh --lan 192.168.1.0/24@wlan0 [--lan CIDR@IFACE ...]
```

Da utente normale: chiede la password sudo quando serve. Senza `--lan` propone le sottoreti attuali e
chiede quali consentire.

- Abilita grd in modalità `extend`, view-only, con certificato TLS proprio e password casuale di
  32 caratteri; apre la porta 3389 in `ufw` solo dalle LAN indicate.
- Il cavo diretto (link-local `169.254.0.0/16`) è consentito in automatico sulle interfacce via cavo.
  Le regole sulle interfacce via cavo usano `en+` (tutte quelle che iniziano con `en`): un adattatore
  USB cambia nome cambiando porta, e uno collegato dopo `host-setup.sh` funziona lo stesso.
- Scrive `~/.config/olass/sd.conf` (permessi 600): host, utente, password, impronta del
  certificato. È il file che finisce sulla chiavetta.
- Rilanciarlo **sostituisce** le LAN consentite: indica di nuovo tutte quelle che vuoi.
- `--dry-run` mostra cosa farebbe senza toccare nulla.
- `--rotate` genera nuovo certificato e nuova password (es. chiavetta persa): poi **riscrivi la
  chiavetta**, quella vecchia non si collega più.

Se cambi il nome host: rilancia `host-setup.sh`, poi riscrivi la chiavetta (la chiavetta cerca
`<nomehost>.local`).

## 2. Costruire l'immagine

```sh
./build-freerdp.sh   # una volta, e dopo una modifica in client/: FreeRDP personalizzato e olass-client → build/repo/
./build-stick.sh     # → build/olass-os.img e build/SOURCES.txt
```

Entrambi avviano una VM Alpine usa-e-getta in QEMU/KVM; non scrivono mai su un disco reale.

## 3. Scrivere la chiavetta

```sh
sudo ./write-stick.sh            # l'unica chiavetta USB collegata
sudo ./write-stick.sh /dev/sdX   # se ce n'è più di una
sudo ./write-stick.sh --client olass   # sceglie il client: freerdp, olass o opendisplay
```

(Lanciato senza `sudo` si rilancia da solo con `sudo`.)

- `--client` viene salvato come `SD_CLIENT` nel `sd.conf` della chiavetta. Senza l'opzione vale la riga in
  `~/.config/olass/sd.conf` dell'host, e senza quella `freerdp`. Il riepilogo mostra il client prima della
  conferma.
- `--client opendisplay` non ha bisogno della configurazione dell'host, e lascia fuori dalla chiavetta nome
  e password dell'host. Per tenere FreeRDP come ripiego su una chiavetta così, scrivi
  `SD_CLIENT=opendisplay` nel `sd.conf` dell'host invece di usare l'opzione.
- Accetta solo dischi USB interi fino a 300 GB, non montati dal sistema, senza volumi cifrati, LVM o
  RAID.
- Mostra modello, dimensione, numero di serie e partizioni, poi chiede di scrivere la parola di
  conferma (`SCRIVI` in italiano, `WRITE` in inglese). **Tutto il contenuto della chiavetta viene
  cancellato**, tranne gli abbinamenti dei portatili (`opendisplay`), che vengono letti prima e rimessi.
- Chiede la lingua della chiavetta (vedi [Lingue](#lingue)); Invio tiene la lingua del desktop.
- Poi chiede nome e password del wifi; nome vuoto = solo cavo. Nome fino a 32 byte; password WPA da
  8 a 63 caratteri ASCII stampabili, senza virgolette `"`. Le reti aperte (senza password) non sono
  supportate.
- Subito prima di scrivere ricontrolla che la chiavetta sia la stessa e non montata altrove.
- Scrive l'immagine più `sd.conf` (host + lingua + wifi), rilegge per controllo ed espelle la chiavetta.

Da rifare dopo ogni `host-setup.sh --rotate`, dopo un cambio di wifi o di nome host.

## 4. Usarla

Avvia il portatile vecchio dalla chiavetta. Menu di boot (3 s; con un'immagine sui BIOS, semplice su UEFI):

| Voce | Quando |
|---|---|
| **OLaSS-OS** (predefinita) | uso normale |
| **Safe graphics** (`sd.safe`) | grafica rotta o accelerazione GPU che non va: stesso driver video, rendering software (`pixman`) invece di OpenGL |
| **Debug** (`sd.debug`) | console root su tty1 (e sulla porta seriale) per capire cosa non va (log in `/var/log/messages`) |

"Safe graphics" e "Debug" usano sempre FreeRDP. Una chiavetta con il solo OpenDisplay non ha la
configurazione di FreeRDP: lì queste due voci mostrano "Nessuno schermo utilizzabile per OLaSS in questo
avvio" e nessuna immagine dal computer. Debug dà comunque la sua console e l'SSH.

Accesso SSH all'avvio Debug (solo lì, solo con chiave, mai con password): se esiste
`~/.config/olass/debug_ed25519.pub` (oppure il file indicato da `SD_DEBUG_KEY`), `write-stick.sh` lo copia
sulla chiavetta. Creare la chiave una volta: `ssh-keygen -t ed25519 -N '' -f ~/.config/olass/debug_ed25519`.
Collegarsi: `ssh -i ~/.config/olass/debug_ed25519 root@olass.local` (la chiave dell'host della
chiavetta cambia a ogni avvio). Ci sono `ethtool` e `lspci` per la diagnosi della rete.

Rete: prima l'ethernet (DHCP; senza DHCP, link-local con `zcip` per il cavo diretto), il wifi solo se
il cavo non ha collegamento. Con il cavo diretto la chiavetta continua a chiedere il DHCP in
sottofondo: se arriva un router, prende anche quell'indirizzo. Poi la chiavetta cerca
`<nomehost>.local` e si collega da sola.

Dopo l'avvio, in sottofondo, la chiavetta copia in RAM i moduli del kernel e i firmware (modloop, ~320 MB; solo se
restano almeno 512 MB liberi) e si smonta: compare per qualche secondo "Adesso puoi rimuovere la chiavetta", sopra lo
schermo esteso, e la scritta resta nella schermata di stato. Da lì la chiavetta si può togliere. Se qualcosa non va,
la chiavetta resta in uso come prima (`grep sd-toram /var/log/messages`).

Il tasto di accensione spegne il portatile; chiudere il coperchio non lo sospende.

### Messaggi sullo schermo della chiavetta

Mostrati nella lingua della chiavetta; qui il testo italiano.

| Messaggio | Significato | Cosa fare |
|---|---|---|
| Avvio… | la chiavetta si sta avviando, `sd-client` non ha ancora scritto lo stato | attendi qualche secondo |
| Nessuna rete — collega il cavo o controlla il wifi | nessuna interfaccia ha un indirizzo IPv4 (né DHCP né link-local `169.254.x.x`) | collega il cavo o controlla SSID/password del wifi (riscrivi la chiavetta). Riprova da sola ogni 3 s |
| Cerco *host*.local… | rete ok, l'host non risponde via mDNS | host acceso e sulla stessa rete? avahi attivo sull'host? Riprova ogni 3 s |
| Connessione a *host*… | trovato, collegamento RDP in corso | attendi |
| Host bloccato o disconnesso — riconnessione… | sessione caduta, schermo dell'host bloccato, grd fermo, oppure nessuna risposta (una LAN non consentita viene scartata in silenzio da `ufw` → timeout) | sblocca l'host; se non si collega mai, la LAN è tra quelle consentite in `host-setup.sh`? Si ricollega da sola (attese 2 → 4 → 8 → 15 s) |
| Host *host* non raggiungibile — riprovo… | connessione rifiutata attivamente: di solito grd fermo o che rifiuta | grd attivo sull'host (`systemctl --user status gnome-remote-desktop`)? Riprova ogni 3 s |
| Password RDP errata — riscrivi la chiavetta | credenziali cambiate sull'host | riscrivi la chiavetta con `write-stick.sh`. Riprova ogni 60 s |
| Certificato host cambiato — riscrivi la chiavetta | l'host non ha il certificato atteso (rotazione, un host diverso, o qualcuno sulla LAN che lo impersona) | riscrivi la chiavetta. Riprova ogni 60 s, senza mai mandare la password a un host con un altro certificato |
| Configurazione della chiavetta non valida — riscrivila | `sd.conf` mancante o malformato | rilancia `host-setup.sh` se serve, poi riscrivi la chiavetta |

I messaggi di una chiavetta per OpenDisplay sono nella [sua pagina](docs/opendisplay.it.md#messaggi-sul-portatile).

## Lingue

Ogni messaggio per l'utente (script dell'host, `write-stick.sh`, schermo della chiavetta) viene da un
catalogo in `lang/`, un file per lingua: `en.lang` (predefinita e di riserva) e `it.lang`. Ogni riga è
`CHIAVE=testo`, dove `%s` è sostituito da un argomento e `%%` è un `%` letterale.

- Gli script dell'host usano `SD_LANG` se impostata, altrimenti la lingua del desktop (`LANG`),
  altrimenti l'inglese.
- La chiavetta usa la lingua scelta in `write-stick.sh`, salvata come `SD_LANG` in `sd.conf`.
- Un messaggio che manca in un catalogo viene mostrato in inglese.

Per aggiungere una lingua: copia `lang/en.lang` in `lang/<codice>.lang` (due lettere minuscole, es.
`de`), traduci il testo dopo ogni `=`, poi ricostruisci l'immagine (`./build-stick.sh`) e riscrivi la
chiavetta. `sh tests/run.sh` controlla che ogni catalogo abbia le stesse chiavi di `en.lang`.

## Test

```sh
sh tests/run.sh               # unitari, nessuna dipendenza
sh test-vm.sh [--keep]        # integrazione: immagine in QEMU contro il grd reale dell'host
sh test-vm.sh --bad-cert      # impronta del certificato sbagliata: la chiavetta non deve mai collegarsi
sh test-vm.sh --client olass  # le stesse verifiche con olass-client
sh test-vm.sh --measure=60    # poi misura CPU e memoria del client per 60 s
```

`test-vm.sh` richiede `host-setup.sh` già fatto e una sessione GNOME attiva; ferma e riavvia
`gnome-remote-desktop`. Non bloccare lo schermo durante le verifiche. Con `--keep` la VM resta
collegata fino a Invio, per le verifiche manuali. `--bad-cert` non ferma grd e non deve far comparire
nessun monitor. Per OpenDisplay non c'è ancora un `test-vm.sh`. I test del codice Rust sono in
[Sviluppo](docs/development.it.md#test).

## Da verificare su hardware reale

Checklist completa in [docs/hardware-checklist.it.md](docs/hardware-checklist.it.md). Punti noti da osservare:

- l'audio deve restare solo sull'host (nessuna eco);
- su alcuni avvii a freddo il boot restava fermo ~2 minuti su "Waiting for uevents": ora l'attesa è
  limitata a 15 s, da confermare;
- webcam del portatile vecchio visibile sull'host;
- blocco dell'host → "Host bloccato o disconnesso", riconnessione dopo lo sblocco.

## Rischi residui (accettati)

- `sd.conf` sulla chiavetta (partizione FAT) contiene in chiaro la password RDP e quella del wifi: chi
  trova la chiavetta può leggerle. Chiavetta persa → `host-setup.sh --rotate` e riscrivine una nuova
  (cambia anche la password del wifi se serve).
- La porta 3389 è aperta da `169.254.0.0/16` su ogni interfaccia via cavo dell'host, anche quelle
  collegate in seguito (serve al cavo diretto).
- Una LAN consentita su un'interfaccia via cavo è accettata da tutte le interfacce via cavo (`en+`), non
  solo da quella scelta; quelle wifi restano legate al loro nome.
- Una rete pubblica (es. wifi) che usa la stessa sottorete di una LAN consentita, sulla stessa
  interfaccia, raggiunge la porta 3389.
- Chi ha accesso fisico al portatile ha accesso completo: la voce di avvio "Debug" dà una console di
  root (e SSH con la chiave di `write-stick.sh`), sullo schermo e sulla porta seriale. Nell'avvio normale
  non c'è nessuna console, e la password di root è bloccata, quindi nessun login la apre. La chiavetta
  e il portatile su cui gira sono affidabili quanto chi li tiene in mano.
- `host-setup.sh` sostituisce credenziali RDP e certificato già impostati in GNOME Remote Desktop.
- Chiunque sia sulla LAN può rispondere alla ricerca mDNS della chiavetta. Il certificato fissato ferma
  FreeRDP prima che invii la password; intanto la chiavetta mostra "Certificato host cambiato" e
  riprova ogni 60 s.
- **View-only non copre gli appunti.** Chi ha le credenziali della chiavetta (una chiavetta persa) ed è
  su una rete consentita può collegarsi con un client RDP qualsiasi e **leggere e scrivere gli appunti
  dell'host**; viene offerto anche il canale audio (riproduzione non verificata). GNOME Remote Desktop
  non ha un'impostazione per spegnere gli appunti; una correzione è proposta upstream
  ([gnome-remote-desktop!483](https://gitlab.gnome.org/GNOME/gnome-remote-desktop/-/merge_requests/483)). La chiavetta non li chiede mai (`-clipboard`). In
  extend un secondo client non ha fatto cadere la sessione della chiavetta, quindi con ogni probabilità
  riceve un monitor virtuale suo e non lo schermo principale: il segnale sarebbe un monitor in più
  nelle impostazioni schermo di GNOME (non verificato).
  Chiavetta persa vuol dire `host-setup.sh --rotate`, subito.

Con `--client opendisplay` i rischi sono altri:

- La chiavetta non contiene nome né password del computer, ma contiene la **chiave privata di ogni
  portatile** che ha avviato (`olass/*.json`, leggibile come il resto) e la password del wifi. Chi la trova
  può fingersi quel portatile e ricevere ciò che metti su quello schermo. Non può agire sul tuo computer
  finché "Il suo mouse" è spento, come all'inizio: da acceso potrebbe muovere il puntatore, cliccare e
  scorrere. Lascialo spento. Chiavetta persa → "Dimentica questo portatile" nella finestra sul computer, e cambia la
  password del wifi.
- Chiunque sia sulla rete può chiedere a un portatile libero di abbinarsi: compare un codice con un nome
  scelto da chi lo chiede. Senza leggere lo schermo del portatile deve indovinare, e le attese dopo i
  codici sbagliati lo limitano a circa 130 tentativi al giorno su un milione. Scrivi un codice solo se
  l'abbinamento l'hai avviato tu.
- Il computer che sta usando un portatile come schermo può accenderne la webcam, spegnerlo e riavviarlo.
- La cifratura segue una proposta fatta a OpenDisplay che il progetto non ha ancora accettato
  ([pull request 464](https://github.com/peetzweg/opendisplay/pull/464)). Può cambiare, e allora portatili
  e computer andrebbero aggiornati insieme.

Restano a protezione il certificato fissato, la password casuale di 32 caratteri, il firewall e la
modalità view-only (niente tastiera né mouse).

## Limiti noti

Questi riguardano GNOME Remote Desktop; i limiti di OpenDisplay sono nella
[sua pagina](docs/opendisplay.it.md#limiti).

- **Le finestre tornano sullo schermo principale** ogni volta che la sessione cade (host bloccato, cambio
  di rete): ogni riconnessione crea un monitor virtuale nuovo, che GNOME non riconosce come quello di
  prima. Vanno ritrascinate.
- **Il blocco automatico dello schermo dell'host** chiude la sessione: con il valore predefinito di
  GNOME il secondo schermo si spegne dopo 5 minuti senza tastiera né mouse sull'host, anche se lo stai
  guardando. Se è un problema, alza il ritardo nelle impostazioni Energia di GNOME,
  oppure `gsettings set org.gnome.desktop.session idle-delay 900` (secondi).
- **Alt+Tab elenca le finestre di tutti i monitor**, secondo schermo compreso: è GNOME. Clicca su una
  finestra per portarla in primo piano sul suo schermo, oppure usa un'estensione GNOME che limita il
  selettore al monitor corrente.
- **La chiavetta usa una rete alla volta** (il cavo se ha link, altrimenti il wifi). Il firewall
  dell'host deve consentire la rete di quella strada: un cavo collegato direttamente a una porta
  dell'host condivisa da NetworkManager ("shared", `10.42.0.0/24`) richiede di scegliere quella rete in
  `host-setup.sh`, altrimenti la chiavetta mostra "Host bloccato o disconnesso" per sempre.
- Sul portatile di prova (4 GB) FreeRDP è arrivato a circa 1,7 GB di memoria dopo qualche minuto di video
  a schermo intero. Un portatile con 2 GB potrebbe esaurirla: da misurare. `olass-client` è rimasto a
  108-125 MB sullo stesso portatile ([prestazioni](docs/reports/performance.it.md)).
- **Con `olass` o FreeRDP il puntatore fa parte del video**, perché è GNOME a disegnarlo lì: si muove al
  ritmo dei fotogrammi.
- **Sui computer con una GPU Intel recente** (da Meteor Lake in poi) GNOME Remote Desktop 51.1 non riesce a
  codificare in H.264 e ripiega su RemoteFX, molto più pesante per un portatile vecchio
  ([issue 384](https://gitlab.gnome.org/GNOME/gnome-remote-desktop/-/work_items/384)).

## Struttura

- `alpine/` — chiave di firma delle release di Alpine, per controllare l'ISO da cui partono le build
- `bench/` — il misuratore di CPU e memoria usato da `test-vm.sh --measure`
- `client/` — `olass-client`, in Rust; `client/secure/` è l'abbinamento e la cifratura, in comune con il
  lato computer; `client/art/` il sorgente delle immagini
- `docs/` — i documenti elencati sopra
- `host/` — configurazione dell'host
- `lang/` — cataloghi dei messaggi (un file per lingua) e il loro caricatore
- `stick/` — contenuto della chiavetta (apkovl, `sd-client`, `sd-identity`, `sd-power`, rete, voci di boot)
- `tests/` — test unitari in shell, e il controllo che i documenti corrispondano nelle due lingue

Il prefisso `sd` (`sd-client`, `sd.conf`, `SD_*`) sta per "second display", il primo nome del progetto.

## Release

La versione sta in `VERSION` ([semver](https://semver.org): PATCH per le correzioni, MINOR per le
funzioni nuove, MAJOR per i cambi che richiedono di riconfigurare l'host o riscrivere la chiavetta).
Ogni release è un tag git `v<VERSION>`. La chiavetta mostra la sua versione nella schermata di stato;
`olass-client` aggiunge il commit da cui è stato costruito, per esempio `0.1.5 (6fab615)`.

Passi di una release: aggiorna `VERSION` e fai commit, esegui `./build-freerdp.sh` e
`./build-stick.sh`, crea il tag `v<VERSION>` e allega alla release GitHub `build/olass-os.img`,
`build/SOURCES.txt` e `build/repo/olass-client-vendor.tar.gz`, il sorgente delle crate Rust di
olass-client. `SOURCES.txt` rimanda a quel file con URL e sha256: va pubblicato esattamente quello
della stessa build.

## Licenza

[GPL-3.0-only](LICENSE) © 2026 [Giuseppe Patanè](https://www.pataneconsulting.com/). Software libero: puoi usarlo, studiarlo, condividerlo e modificarlo secondo la GNU General Public License, solo versione 3. Senza alcuna garanzia.

### Brevetti H.264

La chiavetta decodifica il video H.264 con software libero, così come lo compila Alpine Linux: per `olass-client`, il decoder della GPU tramite VA-API quando c'è e OpenH264 (BSD-2-Clause) altrimenti; per FreeRDP, OpenH264 e FFmpeg. La licenza di brevetto di Cisco per OpenH264 copre solo i binari distribuiti da Cisco, non queste build. In alcuni paesi H.264 è coperto da brevetti: se dai chiavette ad altre persone, controlla se dove vivi serve una licenza. Senza un decoder `olass-client` funziona lo stesso con GNOME Remote Desktop, con il codec RemoteFX; con OpenDisplay non mostra nulla, perché lì H.264 è l'unico codec. Anche la webcam del portatile è codificata in H.264, con OpenH264.

### Dare una chiavetta a qualcun altro

La chiavetta contiene pacchetti di Alpine Linux, alcuni sotto GPL (il kernel Linux, busybox e altri).
Chi dà a qualcun altro una chiavetta o l'immagine distribuisce quei binari, e deve offrirne il
sorgente. Ogni immagine lo elenca in `SOURCES.txt`, nella radice della chiavetta e in `build/`:
versione, licenza e commit di Alpine aports di ogni pacchetto, come viene ricompilato il nostro
FreeRDP, e le crate Rust di olass-client, il cui sorgente è il file di release
`olass-client-vendor.tar.gz` (URL e sha256 in `SOURCES.txt`; `build/repo/` dopo una tua build).

- Consegna `SOURCES.txt` insieme alla chiavetta o all'immagine.
- Fornisci anche il sorgente: insieme alla chiavetta, oppure con un'offerta scritta, valida almeno
  tre anni, di fornirlo (GPL-2.0 sezione 3, GPL-3.0 sezione 6).
- Col tempo Alpine toglie le versioni vecchie dai suoi server: se distribuisci chiavette, tieni una
  tua copia del sorgente, `olass-client-vendor.tar.gz` compreso.
