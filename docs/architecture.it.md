[English](architecture.md) · **Italiano**

# Architettura

Come lavorano insieme le parti di OLaSS-OS, nel branch di sviluppo della versione 2.0. Come si usa è nel
[README](../README.it.md); i messaggi sulla rete sono in [Protocollo](protocol.it.md).

## Il quadro completo

La chiavetta avvia Alpine Linux in memoria ed esegue un solo programma che riempie lo schermo. Le combinazioni sono
tre, scelte da `SD_CLIENT` nel `sd.conf` della chiavetta:

| `SD_CLIENT` | Chi si collega a chi | Lato computer | Protocollo |
|---|---|---|---|
| `freerdp` | il portatile al computer | GNOME Remote Desktop | RDP |
| `olass` | il portatile al computer | GNOME Remote Desktop | RDP |
| `opendisplay` | il computer al portatile | `od-sender olass serve` | OpenDisplay su TLS |

In tutti e tre il computer crea un monitor virtuale, lo codifica come video e lo manda; il portatile lo decodifica e
lo mostra. Il portatile non manda mai tastiera o mouse.

## Dall'accensione all'immagine

```mermaid
flowchart TD
  A[Menu di boot] --> B[Alpine parte in RAM]
  B --> C[sd-config: copia sd.conf, prepara l'utente display]
  C --> D[sd-identity load, solo per opendisplay]
  C --> E[sd-net: cavo, poi wifi]
  D --> F[greetd avvia sd-session]
  E --> F
  F -->|olass o opendisplay| G[olass-client]
  F -->|freerdp, Safe graphics, Debug| H[cage con sd-client e FreeRDP]
  G -->|nessuno schermo utilizzabile, o 5 errori rapidi| H
  B --> I[In sottofondo: sd-toram, sd-identity watch, sd-power]
```

| Parte | Eseguita come | Compito |
|---|---|---|
| `sd-config` | root | copia `sd.conf` dalla chiavetta in `/etc/olass`, leggibile solo da root e dall'utente display |
| `sd-net` | root | prima il cavo, il wifi se il cavo non ha collegamento |
| `sd-identity` | root | dà a ogni portatile la sua chiave, e salva gli abbinamenti sulla chiavetta |
| `sd-power` | root | spegne o riavvia il portatile quando `olass-client` lo chiede |
| `sd-toram` | root | copia i moduli del kernel in RAM, così la chiavetta si può togliere |
| `sd-session` | display | sceglie il client e lo riavvia se termina |
| `sd-client` | display | tiene collegato FreeRDP, e traduce i suoi codici di uscita in messaggi |
| `olass-client` | display | tutto ciò che c'è sullo schermo per `olass` e `opendisplay` |

L'utente display non ha una shell né diritti oltre a video, dispositivi di ingresso e postazione. Ciò che richiede
root lo fanno i piccoli programmi qui sopra, che da lui accettano il meno possibile: `sd-power` conosce solo le parole
`poweroff` e `reboot`; `sd-identity` legge il file dell'utente solo passando dall'utente stesso.

## olass-client

Un solo programma in Rust che disegna direttamente sullo schermo (DRM/KMS), senza compositor.

| Modulo (`client/src/`) | Cosa fa |
|---|---|
| `app` | ciclo principale, riconnessione e avvisi per RDP |
| `session` | RDP con IronRDP: grafica, H.264, puntatore, canale della webcam, thread di rete |
| `od` | OpenDisplay: annuncio, abbinamento, sessione, video, webcam e spegnimento |
| `present` | lo schermo: page flip, puntatore hardware, fotogramma ombra |
| `cam` | la webcam (V4L2, YUYV) e la sua codifica H.264 |
| `status` | la schermata di attesa: immagine, messaggio e versione |
| `config`, `i18n`, `logic`, `pin` | `sd.conf`, lingue, attese tra i tentativi, certificato fissato |

Tre scelte spiegano gran parte del codice:

- **Non legge mai dalla memoria dello schermo.** Sulle schede grafiche vecchie ci vuole fino a un secondo. Le immagini
  si compongono in RAM, e si scrive solo ciò che è cambiato.
- **La rete ha un suo thread di lettura**, così il puntatore e le risposte al computer non aspettano il
  video.
- **La decodifica ripiega da sola**: la GPU (VA-API) quando c'è, poi OpenH264 sul processore. Con RDP
  c'è un terzo gradino, RemoteFX.

### I thread con OpenDisplay

```mermaid
flowchart LR
  P[Computer] -->|9002| N[rete]
  P -->|9003| C[abbinamento]
  P -->|9004| S[webcam e spegnimento]
  N -->|H.264| V[decodifica]
  N -->|puntatore| D[schermo]
  V -->|immagini| D
  C -->|codice| D
```

La coda davanti al decoder contiene al massimo 30 immagini o 16 MB. Se si riempie, viene svuotata e si chiede al
computer un fotogramma chiave. Un decoder in ritardo decodifica comunque tutto, ma mostra solo l'immagine più
recente, almeno una ogni 100 ms.

## Il lato computer per OpenDisplay

È una copia locale del programma Linux di OpenDisplay, non ancora pubblicata, con queste aggiunte:

| Parte | Compito |
|---|---|
| `od-sender olass serve` | il servizio: un processo per ogni portatile abbinato con "Collega" acceso |
| `od-sender run --to olass:ID` | un singolo collegamento: trova il portatile dall'id, verifica i due lati, crea il monitor, trasmette |
| webcam | una telecamera PipeWire per ogni portatile, alimentata solo mentre un programma la usa |
| `olass-window` | la finestra, che esegue gli stessi comandi del terminale |

Un processo che termina riparte dopo 10 secondi, o dopo 60 se il portatile ha detto di non conoscere il
computer. L'input del portatile è rifiutato se l'utente non lo permette. Su GNOME il puntatore viaggia separato dal
video, quindi muoverlo non costa un'immagine nuova.

## Identità e abbinamento

Ogni portatile ha la sua chiave P-256 e il suo id, creati la prima volta che parte da quella chiavetta. Sulla chiavetta stanno in
`olass/CHIAVE.json`, dove `CHIAVE` è un hash dell'UUID della macchina, o del suo indirizzo MAC se l'UUID manca. In RAM
il file è dell'utente display; `sd-identity watch` si accorge quando un abbinamento lo cambia e lo riscrive sulla
chiavetta, in un solo passo, così togliere la chiavetta a metà lascia il file vecchio.

## Da cosa dipende il progetto

| Componente | Versione | Perché è fissata |
|---|---|---|
| Alpine Linux | 3.25 | la firma dell'ISO viene controllata |
| IronRDP | commit `a150b28` | ciò che ci serve non è in una release |
| `opendisplay-proto`, `opendisplay-session` | 1.37.1 (`b9a70fa`) | deve corrispondere al lato computer |
| abbinamento e cifratura | il nostro `client/secure`, secondo la pull request 464 di OpenDisplay (`3b133f2`) | la proposta non è ancora accettata |

Il progetto è GPL-3.0-only, come le librerie Rust di OpenDisplay.
