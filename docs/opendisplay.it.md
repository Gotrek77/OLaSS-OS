[English](opendisplay.md) · **Italiano**

# Usare OLaSS-OS con OpenDisplay

Come si usa una chiavetta scritta con `--client opendisplay`: il portatile si abbina una volta con un codice, poi
il computer lo trova da solo ogni volta che è acceso.

> **In sviluppo, non rilasciato.** Il programma per il computer è una copia modificata di
> [OpenDisplay](https://github.com/peetzweg/opendisplay) che non è ancora pubblicata, quindi oggi non puoi
> averla. Questa pagina descrive come funziona, per quando lo sarà.

## Cosa serve

| | Provato | Non provato |
|---|---|---|
| Computer | GNOME 51.2 su Wayland | KDE Plasma, Sway, Hyprland, X11: il codice viene da OpenDisplay |
| Portatile | HP Pavilion dv6700 (2008), macchine virtuali | tutto il resto |
| Rete | lo stesso wifi per entrambi | cavo |

I computer Windows e macOS sono previsti, e non ancora iniziati. Computer e portatile devono essere sulla stessa
rete, e lì mDNS deve funzionare. Le porte le apre il portatile; il computer non ne apre nessuna.

## Sul portatile

1. Scrivi la chiavetta con `./write-stick.sh --client opendisplay`. `host-setup.sh` non serve.
2. Avvia il portatile dalla chiavetta. Mostra il suo nome e "abbinalo dal computer".
3. Dopo l'abbinamento aspetta qualche secondo prima di togliere la chiavetta: l'abbinamento viene salvato lì. Se
   la chiavetta è già fuori, l'abbinamento dura fino allo spegnimento, e lo schermo lo dice.

Una sola chiavetta può avviare più portatili: tiene un'identità per ciascuno. Anche riscrivendola restano.

## Sul computer

Il programma si installa per un solo utente, senza root, con `install-olass-host.sh`. Aggiunge il servizio
`olass-host`, che parte con il desktop, e l'applicazione **OLaSS**. `install-olass-host.sh --remove`
li toglie e conserva gli abbinamenti.

Per abbinare un portatile:

1. Apri OLaSS e premi "Abbina…" accanto al portatile.
2. Il portatile mostra sei cifre e il nome del tuo computer. Scrivile entro due minuti.

Da quel momento si collega da solo. Quando succede, una notifica (in inglese) avvisa che il portatile ora è uno
schermo di questo computer: se non l'hai acceso tu, la chiavetta ce l'ha qualcun altro.

### La finestra

| Comando | Cosa fa | All'inizio |
|---|---|---|
| Collega | collega questo portatile ogni volta che è acceso | acceso |
| Il suo mouse | permette allo schermo di muovere il puntatore, cliccare e scorrere sul computer. I portatili OLaSS non lo fanno mai, quindi lascialo spento: da acceso aiuterebbe solo chi ha la tua chiavetta | spento |
| La sua webcam | offre la webcam del portatile ai programmi del computer | spento |
| Scheda grafica | prepara il video di questo portatile con la scheda grafica del computer (VA-API, Intel o AMD) invece che con la CPU; se la scheda non può, lo fa la CPU. Provata su una scheda Intel, non ancora con un portatile vero | spento |
| Spegni o riavvia | chiede conferma, poi spegne o riavvia il portatile. Solo mentre è collegato | |
| Dimentica questo portatile | toglie l'abbinamento da questo computer | |

| Stato | Significato |
|---|---|
| Non abbinato | è acceso, e questo computer non lo conosce |
| Pronto | è acceso e abbinato, in questo momento non collegato |
| Collegato | è uno schermo di questo computer |
| In uso da un altro computer | un portatile serve un computer alla volta |
| Da abbinare di nuovo | il portatile non conosce più questo computer |
| Spento o su un'altra rete | non risponde |

La finestra è in italiano se lo è il desktop, altrimenti in inglese, errori compresi. Il terminale e il registro sono in inglese.
Un errore che la finestra non conosce appare in inglese, così com'è.

### Le stesse cose dal terminale

```sh
od-sender olass list                         # portatili sulla rete e abbinati
od-sender olass pair [PORTATILE]             # chiede il codice
od-sender olass set PORTATILE --camera on    # anche --auto, --input e --gpu, on oppure off
od-sender olass set PORTATILE --position auto-left   # auto-right, auto-up, auto-down oppure X,Y
od-sender olass power PORTATILE restart      # oppure off
od-sender olass forget PORTATILE
```

`PORTATILE` è il nome, una sua parte, o l'id. Le impostazioni sono in `~/.config/olass/screens.json`; la chiave del
computer e gli abbinamenti sono in `~/.config/olass/host.json`, che è segreto.

## Più portatili

Abbinali uno alla volta: ciascuno è uno schermo a sé, con le sue impostazioni. Ogni collegamento è un processo
separato, quindi un problema su uno non tocca gli altri. La posizione che dai a uno schermo nelle impostazioni del
desktop viene ricordata per ogni portatile. Provato con due portatili virtuali, non ancora con due veri.

## La webcam

Accendi "La sua webcam", poi nel programma che ti serve scegli la telecamera con il nome del portatile. La webcam
è accesa solo mentre un programma la usa, fino a 640x480 a 30 fotogrammi al secondo, senza audio.

Fotocamera di GNOME la spegne anche mentre la sua finestra non è visibile. I programmi la vedono tramite PipeWire. Quelli che leggono solo `/dev/video*` non la vedono.

## Spegnere o riavviare un portatile

- **Spegni**: per usarlo di nuovo devi premere il suo tasto di accensione, con la chiavetta inserita.
- **Riavvia**: prima rimetti la chiavetta. Senza, il portatile avvia il suo sistema.

## Messaggi sul portatile

| Messaggio | Significato | Cosa fare |
|---|---|---|
| *nome* — abbinalo dal computer | nessun computer è ancora abbinato | premi "Abbina…" in OLaSS |
| Codice di abbinamento: 123 456 (*computer*) | un computer chiede di abbinarsi | scrivilo lì, solo se l'hai avviato tu |
| *nome* — in attesa del computer… | abbinato, nessun computer collegato | il computer è acceso, con "Collega" acceso? |
| Nessuna rete — collega il cavo o controlla il wifi | nessun indirizzo sulla rete | controlla il cavo, o riscrivi la chiavetta con il wifi giusto |
| Abbinato fino allo spegnimento: la chiavetta non c'era per salvarlo | non è stato possibile salvare l'abbinamento | rimetti la chiavetta: si salva da solo |
| Nessuno schermo utilizzabile per OLaSS in questo avvio | questa voce di avvio non usa il client OpenDisplay, oppure il client non ha trovato uno schermo utilizzabile | scegli la prima voce, "OLaSS-OS" |

## Problemi

| Cosa vedi | Cosa controllare |
|---|---|
| Il portatile non è nell'elenco | stessa rete? Alcune reti wifi (quelle per ospiti) isolano i dispositivi tra loro |
| "wrong code" (codice sbagliato) | chiedi un codice nuovo: ogni tentativo ha il suo |
| "too many wrong codes" (troppi codici sbagliati) | aspetta il tempo indicato. Cresce da 5 minuti a un'ora |
| "pairing is not possible now" (abbinamento non possibile ora) | un computer sta usando quel portatile: prima scollegalo |
| Non si collega da solo | `journalctl --user -u olass-host` sul computer |

## Limiti

- L'immagine è sempre H.264. Un portatile che non riesce a decodificarla, né con la GPU né via software, non mostra nulla.
- Su un portatile senza puntatore hardware, muovere il mouse rallenta il video: in una macchina virtuale da 60
  a circa 24 fotogrammi al secondo.
- Su KDE il puntatore resta dentro il video: mostrarlo a parte è scritto ma non è stato provato, quindi è spento.
- Se riordini i monitor mentre un portatile manca, può tornare in un altro posto.
- Niente audio: resta sul computer.
- Non si può ancora preparare una chiavetta già abbinata a un computer.
