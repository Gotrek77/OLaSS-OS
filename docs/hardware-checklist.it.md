[English](hardware-checklist.md) · **Italiano**

# Checklist hardware reale

Livello 3 della verifica, dopo i test unitari e `test-vm.sh`: quello che solo un portatile vero può mostrare.
Criterio di "finito": checklist completa su almeno un portatile vecchio.

## Lista

- [ ] ethernet tramite router
- [ ] ethernet con cavo diretto (link-local)
- [ ] solo wifi
- [ ] staccare il cavo con il wifi attivo, e il contrario
- [ ] blocco e sblocco dell'host: riconnessione automatica, cursore e fluidità OK
- [ ] webcam visibile sull'host (Snapshot o videochiamata)
- [ ] voce di boot "Safe graphics" (`pixman`)
- [ ] tempo dall'accensione allo schermo, misurato e annotato

Voci aggiunte (non coperte dalla VM):

- [ ] l'host trovato via mDNS come `<host>.local` (nella VM l'indirizzo è forzato con `SD_HOST_ADDR`)
- [ ] uso della CPU del portatile vecchio durante la decodifica (`top` dalla voce Debug)
- [ ] decodifica hardware VAAPI attiva (log di FreeRDP / `top`: CPU bassa con video a schermo)
- [ ] wifi su chip senza firmware nel modloop (Broadcom b43/wl, Intel ipw2x00): annotare se non va
- [ ] il tasto di accensione spegne il portatile
- [ ] chiudere il coperchio non sospende il portatile
- [ ] la schermata di stato mostra il nome con la versione (`OLaSS-OS` seguito dal contenuto di `VERSION`)

Con OpenDisplay (`--client opendisplay`, versione 2.0 in sviluppo):

- [ ] abbinamento con il codice, poi riconnessione senza codice dopo un riavvio
- [ ] abbinamenti conservati quando si riscrive la chiavetta
- [ ] video a schermo intero con il mouse in movimento: fluidità e CPU del portatile
- [ ] webcam in Fotocamera di GNOME e in una videochiamata nel browser; la luce si spegne chiudendo il programma
- [ ] spegnimento e riavvio dalla finestra sul computer
- [ ] immagine del menu di boot su un BIOS, e della schermata di attesa
- [ ] due portatili veri insieme, per un'ora
- [ ] un'ora senza interruzioni

Da annotare insieme (punti noti):

- audio solo sull'host, nessuna eco;
- eventuale attesa su "Waiting for uevents" all'avvio a freddo (ora al massimo 15 s);
- dopo il blocco dell'host la chiavetta mostra "Host bloccato o disconnesso — riconnessione…" e si
  ricollega dopo lo sblocco.

## Risultati

| Voce | Modello portatile | Data | Risultato | Note |
|---|---|---|---|---|
| ethernet tramite router | | | | |
| ethernet con cavo diretto (link-local) | HP Pavilion dv6700 | 2026-12-16 | KO | link sale/scende ogni ~2,5 s a 100 Mbit (anche nel menu BIOS e con Karaoke OS); a 10 Mbit stabile ma perde pacchetti (16 ARP inviati, 6 ricevuti); `align_errors` su entrambe le schede → guasto fisico (cavo su coppie 1-2/3-6 o presa del portatile). Driver `r8169` corretto (RTL8101e, PHY RTL8201CP). Da riprovare con un altro cavo |
| solo wifi | HP Pavilion dv6700 | 2026-12-16 | OK | Intel 3945ABG (`iwl3945`), firmware dal modloop |
| staccare il cavo con il wifi attivo, e il contrario | | | | |
| blocco e sblocco dell'host: riconnessione automatica, cursore e fluidità OK | HP Pavilion dv6700 | 2026-12-16 | OK | da bloccato FreeRDP esce 147, si ricollega da solo allo sblocco |
| webcam visibile sull'host (Snapshot o videochiamata) | HP Pavilion dv6700 | 2026-12-16 | OK | "HP Webcam" in Snapshot; Chrome da verificare dopo un riavvio completo |
| voce di boot "Safe graphics" (`pixman`) | | | | |
| tempo dall'accensione allo schermo, misurato e annotato | | | | |
| audio solo sull'host (nessuna eco) | HP Pavilion dv6700 | 2026-12-16 | OK |  |
| host trovato via mDNS (`<host>.local`) | | | | |
| uso della CPU durante la decodifica | HP Pavilion dv6700 | 2026-12-16 | OK | YouTube abbastanza fluido, qualche piccolo scatto |
| decodifica hardware VAAPI attiva | HP Pavilion dv6700 | 2026-12-16 | n/a | GPU NVIDIA: niente VAAPI, decodifica su CPU |
| wifi su chip senza firmware (Broadcom b43/wl, ipw2x00) | | | | |
| il tasto di accensione spegne | | | | |
| chiudere il coperchio non sospende | | | | |
| solo wifi | HP Pavilion dv6700 | 2026-12-18 | OK | sessione stabile (0.1.0) |
| cavo diretto, porta dell'host in modalità NetworkManager "shared" (DHCP) | HP Pavilion dv6700 | 2026-12-18 | OK | cavo diverso da quello del 16-12: 100 Mbit full duplex, RTT 0,25 ms, 0 errori, quindi il guasto del 16-12 era il cavo. La rete `10.42.0.0/24` va consentita in `host-setup.sh`. Link-local non provato |
| staccare il cavo con il wifi attivo, e il contrario | HP Pavilion dv6700 | 2026-12-18 | OK | sul wifi in 3 s; cavo riattaccato: torna sul cavo dopo 1 s di interruzione |
| blocco e sblocco dell'host | HP Pavilion dv6700 | 2026-12-18 | OK | blocco automatico di 25 min: riprova ogni ~15 s, si ricollega allo sblocco. Cursore e fluidità non verificati |
| webcam visibile sull'host | HP Pavilion dv6700 | 2026-12-18 | OK | nodo PipeWire "HP Webcam" |
| voce di boot "Safe graphics" (`pixman`) | HP Pavilion dv6700 | 2026-12-18 | OK | riproduzione video simile alla voce normale |
| tempo dall'accensione allo schermo | HP Pavilion dv6700 | 2026-12-18 | 51,5 s | 11 s fino al menu di boot, 40,5 s dal menu al display collegato |
| host trovato via mDNS (`<host>.local`) | HP Pavilion dv6700 | 2026-12-18 | OK | nessun `SD_HOST_ADDR` sulla chiavetta |
| uso della CPU durante la decodifica | HP Pavilion dv6700 | 2026-12-18 | OK | YouTube a schermo intero abbastanza fluido; Core 2 Duo T8100 all'80-90%, 22,5 Mbit/s di media sul cavo |
| decodifica hardware VAAPI attiva | HP Pavilion dv6700 | 2026-12-18 | n/a | GeForce 8400M GS (G86M) con nouveau: manca il firmware VP2, che non è ridistribuibile |
| wifi su chip senza firmware | HP Pavilion dv6700 | 2026-12-18 | n/a | questo portatile ha una Intel 3945ABG |
| chiudere il coperchio non sospende | HP Pavilion dv6700 | 2026-12-18 | OK | sessione non interrotta |
| il tasto di accensione spegne | HP Pavilion dv6700 | 2026-12-18 | OK | pressione breve, 0.1.1 |
| la schermata di stato mostra la versione | HP Pavilion dv6700 | 2026-12-18 | OK | "OLaSS-OS 0.1.1"; `/usr/lib/olass/VERSION` = 0.1.1 |
| nessun SSH annunciato in mDNS nell'avvio normale | HP Pavilion dv6700 | 2026-12-18 | OK | 0.1.1: porta 22 chiusa e niente `_ssh._tcp`; in Debug `_ssh._tcp` torna annunciato |
| `kernel.sysrq` = 0 e `kernel.kptr_restrict` = 1 | HP Pavilion dv6700 | 2026-12-18 | OK | 0.1.1, letti via SSH in Debug |
| popup "puoi togliere la chiavetta" sopra lo schermo esteso | HP Pavilion dv6700 | 2026-12-18 | OK | 0.1.2, avvio normale; la schermata di stato mostra "OLaSS-OS 0.1.2". Con la 0.1.1 il popup veniva coperto dalla finestra di FreeRDP quando la copia in RAM finiva prima |
| password di root bloccata, accesso Debug invariato | HP Pavilion dv6700 | 2026-12-18 | OK | 0.1.3: l'avvio normale si collega come prima ("OLaSS-OS 0.1.3"); Debug: campo di root `*`, `login -f root` su tty1, SSH con chiave funzionante. tty2-6 chiedono una password che nessuno ha |
| password RDP su nessuna riga di comando | HP Pavilion dv6700 | 2026-12-18 | OK | 0.1.4: FreeRDP riceve gli argomenti da stdin (`/args-from:stdin`, `/cert:deny`); si collega all'host come prima |
| webcam visibile sull'host, `--client olass` | HP Pavilion dv6700 | 2026-12-23 | OK | Snapshot di GNOME, 640x480 a 24 fps, si ferma chiudendo il programma |
| video a schermo intero, `--client olass` | HP Pavilion dv6700 | 2026-12-23 | OK | fluido, anche il puntatore, con un GNOME Remote Desktop modificato in locale che non viene distribuito |
| abbinamento con il codice, `--client opendisplay` | HP Pavilion dv6700 | 2026-12-23 | OK | wifi, dalla finestra sul computer |
| abbinamenti conservati riscrivendo la chiavetta | HP Pavilion dv6700 | 2026-12-23 | OK | ricollegato senza codice |
| video a schermo intero con il mouse in movimento, `--client opendisplay` | HP Pavilion dv6700 | 2026-12-23 | OK | wifi, YouTube: 25-50 fps mandati, puntatore fluido. CPU del portatile non misurata |
| webcam, `--client opendisplay` | HP Pavilion dv6700 | 2026-12-23 | KO | un'immagine, poi nulla. Causa trovata e corretta sul lato computer: vedi la riga dopo |
| webcam dopo la correzione, `--client opendisplay` | HP Pavilion dv6700 | 2026-12-23 | OK | Fotocamera di GNOME, wifi, anche con YouTube a schermo intero e il mouse in movimento; la luce si spegne quando il programma smette di usarla |
| riavvio dalla finestra, `--client opendisplay` | HP Pavilion dv6700 | 2026-12-23 | OK | di nuovo schermo da solo dopo 66 s, senza codice |
| spegnimento dalla finestra, `--client opendisplay` | HP Pavilion dv6700 | 2026-12-23 | KO | "is not on the network" mentre era collegato: il comando cercava di nuovo il portatile, e in wifi una ricerca può non trovarlo |
| spegnimento dopo la correzione, `--client opendisplay` | HP Pavilion dv6700 | 2026-12-23 | OK | il comando usa l'indirizzo del collegamento aperto |
| immagine del menu di boot | HP Pavilion dv6700 | 2026-12-23 | OK | BIOS; chiavetta riscritta, abbinamento conservato |
