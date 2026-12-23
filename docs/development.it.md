[English](development.md) · **Italiano**

# Sviluppo

Come si costruisce, si prova e si misura OLaSS-OS, e come si tengono i suoi documenti. Le parti sono descritte in
[Architettura](architecture.it.md).

## Costruire

```sh
./build-freerdp.sh   # pacchetti: FreeRDP e olass-client → build/repo/
./build-stick.sh     # immagine → build/olass-os.img, e build/SOURCES.txt
```

- `build-freerdp.sh` va rilanciato dopo una modifica in `client/`. Rifiuta modifiche senza commit in `client/`, `VERSION`,
  `LICENSE` o `stick/olass-client/`, così il pacchetto corrisponde sempre a un commit.
- Il pacchetto si costruisce senza rete, dalle crate elencate in `Cargo.lock`, ed esegue i test Rust durante la build.
- Le immagini vengono da `client/art/status.svg`. Dopo averlo cambiato lancia `client/art/render.sh`, che richiede `rsvg-convert`
  e ImageMagick, e fai il commit dei risultati.

## Test

| Cosa | Comando | Serve |
|---|---|---|
| Script di shell e documenti | `sh tests/run.sh` | nulla |
| Codice Rust | vedi sotto | Docker |
| Immagine contro GNOME Remote Desktop | `sh test-vm.sh` | KVM, una sessione GNOME, `host-setup.sh` già fatto |
| Portatile vero | [checklist](hardware-checklist.it.md) | un portatile |

`client/` si collega alle librerie di Alpine, quindi i suoi test girano in un container Alpine:

```sh
docker build -t olass-dev - <<'END'
FROM alpine:3.25
RUN apk add --no-cache cargo rust rust-clippy git pkgconf libseat-dev linux-headers \
    font-dejavu openh264 libva-dev clang-libclang
END
run() {
    docker run --rm -v "$PWD:/src:ro" -v olass-cargo:/cargo -w /src/client \
        -e CARGO_HOME=/cargo/home -e CARGO_TARGET_DIR=/cargo/target olass-dev cargo "$@"
}
run test --workspace --locked
run clippy --workspace --all-targets --locked -- -D warnings
```

Alcuni test sono esclusi in partenza perché richiedono una GPU, uno schermo o una webcam veri.

### L'immagine in una macchina virtuale

`test-vm.sh` ferma e riavvia GNOME Remote Desktop, quindi scollega i portatili che lo stanno usando.

| Opzione | Cosa fa |
|---|---|
| `--client freerdp` o `olass` | il client sulla chiavetta |
| `--expect-avc` | fallisce se il computer non ha mandato H.264 (con `--client olass`) |
| `--bad-cert` | impronta sbagliata: la chiavetta non deve mai collegarsi |
| `--keep` | lascia la macchina collegata fino a Invio |
| `--measure=SECONDI` | CPU e memoria del client, dopo le verifiche |

Per OpenDisplay non c'è uno script così: le prove fatte finora sono state manuali, con il lato portatile in una macchina
virtuale e il lato computer in un container con un GNOME suo.

### Esaminare un problema sul portatile

La voce Debug del menu di boot dà una console di root e, con la chiave di `write-stick.sh`, l'SSH. Usa FreeRDP; aggiungendo
`sd.olass` alla riga di avvio anche lì gira `olass-client`. Il client scrive in `/var/log/messages`.

| Comando sul portatile | Uso |
|---|---|
| `olass-client run --timing` | tempo di decodifica e di disegno di ogni fotogramma (solo RDP) |
| `olass-client run --record FILE` | registra la grafica di un collegamento RDP. Contiene ciò che era sullo schermo: va tenuta privata |
| `olass-client replay FILE LARGHEZZA ALTEZZA` | riproduce una registrazione senza schermo, per misurare la decodifica |
| `olass-client test-pattern SECONDI` | bande colorate, per controllare il solo schermo |
| `sd-measure SECONDI NOME...` | CPU media e memoria dei programmi |

## Regole

- FreeRDP resta il predefinito finché l'autore non decide altro.
- Nulla di questo branch va unito a `main`, etichettato o rilasciato prima di quella decisione.
- Mai distribuire un GNOME Remote Desktop modificato. Una misura fatta con uno modificato lo dichiara.
- Codice e commenti sono in inglese; i messaggi per l'utente stanno in `lang/`, in ogni lingua.
- Ciò che arriva dalla rete, da un dispositivo o dalla chiavetta si controlla prima di usarlo.
- Nel repository niente registrazioni di schermi o webcam veri, password, indirizzi o nomi di macchine.

## Documenti

Ogni documento esiste in inglese (`X.md`) e in italiano (`X.it.md`). **Una modifica al codice aggiorna entrambi nello stesso
commit**: opzioni, messaggi, porte, limiti, valori predefiniti e cosa è stato provato.

`tests/docs.test.sh`, compreso in `tests/run.sh`, controlla che ci siano entrambi i file con gli stessi titoli, tabelle, elenchi e
blocchi di codice, e che i link tra i documenti portino da qualche parte. Non può dire se il testo è vero o tradotto bene: questo
spetta a chi fa la modifica.

- I fatti si prendono dal codice, e le misure da una prova, con le sue condizioni.
- Si dice cosa non è stato provato.
- Le relazioni tecniche descrivono un lavoro fatto in un certo momento: si correggono gli errori, e i risultati nuovi si aggiungono con la data.
