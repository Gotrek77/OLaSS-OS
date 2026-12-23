[English](webcam.md) · **Italiano**

# Relazione tecnica: la webcam del portatile

Dicembre 2026, branch di sviluppo della versione 2.0. Come la webcam del portatile vecchio diventa una telecamera del computer, e un
guasto che i test non mostravano.

## Due strade

| | GNOME Remote Desktop | OpenDisplay |
|---|---|---|
| Canale | quello di RDP per le webcam (MS-RDPECAM) | il nostro canale laterale ([protocollo](../protocol.it.md#canale-laterale)) |
| Chi decodifica | GNOME Remote Desktop | `od-sender`, con OpenH264 |
| Sul computer | telecamera PipeWire | telecamera PipeWire, una per ogni portatile |
| Attiva in partenza | sì | no: "La sua webcam" nella finestra |

La parte sul portatile è la stessa: legge la webcam (V4L2, solo YUYV, al massimo 640x480 e 30 fotogrammi al secondo), e codifica in H.264 con
OpenH264. Una webcam che dà solo MJPEG non viene offerta.

## Scelte

- **Accesa solo quando serve.** La webcam e la sua luce si accendono quando un programma sul computer apre la telecamera, e si spengono quando la chiude.
- **Le immagini in ritardo si saltano prima di codificarle.** Ogni immagine H.264 ha bisogno delle precedenti, quindi una volta codificata non si può perdere.
- **Di ciò che dice la webcam non ci si fida.** Un dispositivo USB scrive da sé il proprio nome e le dimensioni: si controllano prima di usarli, e un buffer può
  essere al massimo di 8 MB.
- **Un collegamento suo.** Dallo schermo al computer OpenDisplay trasporta solo piccoli messaggi di testo, quindi il video non ci sta.

## Misure su RDP

HP Pavilion dv6700, webcam a 640x480 e 24 fotogrammi al secondo, schermo in H.264 con il GNOME Remote Desktop modificato dall'autore (non
distribuito), 23 dicembre 2026. CPU di `olass-client`, in percentuale di un core su due.

| | CPU | Memoria |
|---|---|---|
| Video a schermo intero, webcam spenta | 36% | 112 MB |
| Video a schermo intero, webcam accesa | 78% | 125 MB |
| Desktop fermo, webcam accesa | 28% | 125 MB |

Con OpenDisplay la CPU non è ancora stata misurata.

## L'immagine che restava ferma

Il 23 dicembre 2026, con la prima webcam vera su OpenDisplay, Fotocamera di GNOME ha mostrato un'immagine e poi più nulla. Il portatile
trasmetteva e il computer decodificava.

**Causa.** In PipeWire il nodo che dà il ritmo deve anche tenere l'orologio di tutto il grafo, e ogni immagine deve portare il suo orario. Il nostro non faceva
né l'una né l'altra cosa. Un programma che mostra ogni immagine al suo orario aspettava un momento che non arrivava mai.

**Perché i test non l'avevano visto.** Il programma di prova prendeva le immagini appena arrivavano, senza guardare l'orologio. I programmi veri lo guardano.

**Correzione.** Ora il nodo fa avanzare l'orologio e scrive l'orario su ogni immagine. Riprodotto e verificato con un programma di prova sincronizzato
e una webcam simulata:

| | Immagini mostrate in 7 s | Perse |
|---|---|---|
| Prima | 0 | non contate |
| Dopo | 196 | 0 |

**Lezione.** Ora la webcam si prova con programmi che seguono l'orologio, come quelli veri.

Lo stesso giorno è stata provata con la webcam vera, sull'HP Pavilion dv6700 in wifi: Fotocamera di GNOME mostra il video in movimento, e resta
fluida insieme a un video di YouTube a schermo intero e al mouse in movimento, a giudizio dell'autore. Intanto il computer mandava lo schermo a 30-59
fotogrammi al secondo, non ha mai dovuto mandare un nuovo fotogramma chiave, e il suo programma usava il 27% di un core.

Fotocamera di GNOME ferma da sola la webcam quando la sua finestra non è più visibile, e la riaccende quando torna visibile: la luce la segue.

## Limiti

- I programmi che leggono solo `/dev/video*` non vedono la telecamera.
- Niente audio.
- Con RDP, una webcam collegata durante una sessione viene vista alla sessione successiva.
- Non provati: videochiamate nel browser con OpenDisplay, e due webcam vere insieme. Due simulate funzionano insieme.
