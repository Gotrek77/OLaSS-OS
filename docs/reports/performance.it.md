[English](performance.md) · **Italiano**

# Relazione tecnica: prestazioni del client

Dicembre 2026, branch di sviluppo della versione 2.0. Perché esiste `olass-client`, cosa era lento, cosa l'ha corretto e
cosa resta aperto.

## In sintesi

- Su un portatile del 2008 `olass-client` usa circa 110 MB di memoria, mentre FreeRDP e i programmi che gli servono ne usano tra 0,6 e 1,6 GB.
- Con H.264 usa anche un terzo di processore in meno (66% contro 97% di un core). Con RemoteFX no: 126%
  contro circa 120%.
- Il guadagno più grande è venuto dal non leggere mai la memoria della scheda grafica: da 0,8 secondi a 17 millisecondi per
  fotogramma.
- Il puntatore a scatti aveva due cause: sul computer era disegnato dentro il video, e sul portatile aspettava dietro
  al video nella stessa coda.

**I risultati con H.264 e con il puntatore separato su RDP sono stati ottenuti con un GNOME Remote Desktop modificato dall'autore, che
non viene distribuito.** Con la 51.1 ufficiale, i computer con una GPU Intel recente mandano RemoteFX.

## Come è stato misurato

| | |
|---|---|
| Portatile | HP Pavilion dv6700: Core 2 Duo T8100 (2 core, 2,1 GHz), 4 GB, GeForce 8400M GS, wifi 802.11g, pannello 1280x800 |
| Computer | Intel Arrow Lake, GNOME 51.2, GNOME Remote Desktop 51.1 |
| Contenuto | un video di YouTube a schermo intero sullo schermo del portatile |
| Strumento | `sd-measure 60`: CPU media in 60 secondi, in percentuale di un core (due core fanno 200%), e memoria alla fine |

FreeRDP ha bisogno di Xwayland e di un compositor, contati insieme a lui. I video non erano gli stessi in ogni sessione: i numeri si
confrontano dentro una tabella, non tra tabelle diverse.

## Risultati su RDP

| Codec | Client | CPU | Memoria | Fotogrammi al secondo |
|---|---|---|---|---|
| RemoteFX | FreeRDP | 119-121% | 1,2-1,6 GB | non misurati |
| RemoteFX | `olass-client` | 126% | 114 MB | circa 21 |
| H.264 (GNOME Remote Desktop modificato) | FreeRDP | 97% | 583 MB | non misurati |
| H.264 (GNOME Remote Desktop modificato) | `olass-client` | 66% | 108 MB | circa 33 |

A desktop fermo, in una macchina virtuale: 0% per entrambi, 60 MB contro 274 MB.

## Cosa era lento e cosa è cambiato

RemoteFX sullo stesso portatile, un passo dopo l'altro:

| Passo | Fotogrammi al secondo | Decodifica | Disegno |
|---|---|---|---|
| Prima versione | inutilizzabile: la sessione cadeva ogni 20-40 s | 12-70 ms | 0,2-1 s |
| Disegnare in RAM, mai leggere la memoria della scheda | circa 15 | 40,5 ms | 16,8 ms |
| Decodificare su entrambi i core, compilare per la velocità e non per lo spazio | circa 19 | 26,9 ms | 17,1 ms |
| Confermare il fotogramma mentre aspetta lo schermo | circa 21 | 26,7 ms | 6,7 ms |

### Leggere la scheda grafica

Dopo ogni cambio di pagina il client copiava le zone modificate dal buffer mostrato a quello successivo. Su questa scheda quei buffer
stanno nella memoria video, che il processore scrive in fretta e legge lentissimamente. Una macchina virtuale non lo fa vedere, perché la sua
"memoria video" è RAM normale. Ora una copia dello schermo sta in RAM, e la scheda viene solo scritta.

### Decodificare RemoteFX

Su flussi identici, il decoder di IronRDP ha impiegato da 1,8 a 3,8 volte il tempo di FreeRDP (a 1280x800, sul computer: 10,8-18,9 ms per
fotogramma contro 2,8-10,4 ms). Gran parte è un costo fisso per ogni riquadro di 64x64: copie, azzeramenti e allocazioni. Due core e una
compilazione per la velocità aiutano, ma non chiudono il divario. H.264 evita il problema.

### Perché il computer non mandava H.264

GNOME Remote Desktop 51.1 chiede alla GPU una memoria che sia insieme coerente e in cache. Le GPU Intel recenti (Meteor Lake, Arrow
Lake) non hanno un tipo così, quindi il suo codificatore H.264 non parte e ogni client riceve RemoteFX. È un problema noto
([issue 384](https://gitlab.gnome.org/GNOME/gnome-remote-desktop/-/work_items/384)) con una correzione proposta
([merge request 454](https://gitlab.gnome.org/GNOME/gnome-remote-desktop/-/merge_requests/454)); nessuna delle due è nostra.

## Il puntatore

GNOME Remote Desktop disegna il puntatore dentro il video di uno schermo esteso, quindi si muove al ritmo dei fotogrammi. Con una modifica
locale che lo manda a parte non era ancora fluido: sul portatile c'erano sempre 130-300 KB di dati non letti, da 1 a 3
secondi di ritardo. Il computer decide quanti fotogrammi tenere in viaggio in base al tempo di una risposta, e la nostra risposta aspettava
dietro ai fotogrammi, quindi la coda si teneva piena da sola.

| | Prima | Lettura anticipata | Thread di rete separato |
|---|---|---|---|
| Dati non letti | 130-300 KB | 0-3 KB | 0 |
| Spostamenti del puntatore mostrati al secondo | circa 28 | 29-48 | 50-57 |
| Dall'arrivo allo schermo, mediana | circa 850 ms (stimati per correlazione) | 10 ms | 5 ms |
| Lo stesso, l'1% più lento | non misurato | 80 ms | 21 ms |

Con un video molto pesante (fino a 2,8 MB/s) la coda nel client è dovuta crescere da 4 a 16 MB: con 4 MB la lettura si fermava fino a
4 secondi. In quel caso si riempie anche il wifi, e il client non può farci nulla.

## Con OpenDisplay

Il 23 dicembre 2026 lo stesso portatile è stato usato in wifi con OpenDisplay e un video di YouTube a schermo intero:

- 25-50 fotogrammi al secondo mandati; circa 3900 fotogrammi senza chiedere un nuovo fotogramma chiave;
- il servizio sul computer ha usato 45 secondi di processore in 18 minuti, e al massimo 104 MB;
- l'autore ha giudicato il puntatore perfetto e l'immagine molto migliore di prima.

Non sono dati confrontabili direttamente con le tabelle sopra. In una macchina virtuale senza puntatore hardware, muovere il mouse abbassa il
video da 60 a circa 24 fotogrammi al secondo, perché ogni movimento è un'immagine nuova da mostrare.

### Su una rete lenta

Misurato il 26 dicembre 2026 in container sul computer, con una rete rallentata dal kernel e un film che chiede circa
10 Mbit/s (1280x800, 30 fotogrammi al secondo). Il ritardo va dalla cattura all'arrivo del fotogramma intero: decodifica e
disegno non sono compresi.

| Rete | Prima: fotogrammi al secondo | Prima: ritardo, mediana / 5% più lento | Ora: fotogrammi al secondo | Ora: ritardo, mediana / 5% più lento |
|---|---|---|---|---|
| 12 Mbit/s | 30 | 34 / 37 ms | 30 | 38 / 49 ms |
| 6 Mbit/s | 17 | 1439 / 1599 ms | 30 | 37 / 112 ms |

I fotogrammi aspettavano nel socket e nel servizio. Ora lì ne può aspettare poco, e l'immagine diventa meno dettagliata quando la rete non
regge, poi piano piano migliora. Quando la rete rallenta di colpo, il ritardo arriva per un momento a circa 0,6 secondi.

### CPU o scheda grafica

8 secondi dello stesso film, alla stessa dimensione (10 Mbit/s), su un Intel Arrow Lake con FFmpeg:

| | x264 (CPU) | VA-API (scheda grafica) |
|---|---|---|
| Tempo di processore | 1,89 s | 0,37 s |
| Somiglianza all'originale (SSIM) | 0,895 | 0,897 |
| Tempo per un fotogramma nel servizio, mediana | 2,2 ms | 3,5 ms |

Su una rete lenta VA-API è più prudente: ogni cambio di qualità le costa un fotogramma chiave.

## Non misurato

- La CPU del portatile con OpenDisplay, da solo e con la webcam accesa.
- Il ritardo tra lo schermo del computer e quello del portatile.
- Il tempo dall'accensione all'immagine con il client nuovo (51,5 s con FreeRDP, versione 0.1.0).
- Sessioni di più di un'ora, e qualsiasi altro portatile.
