[English](opendisplay.md) · **Italiano**

# Relazione tecnica: perché la versione 2.0 usa OpenDisplay

Dicembre 2026. La decisione di costruire la 2.0.0 sul protocollo e sui programmi di
[OpenDisplay](https://github.com/peetzweg/opendisplay), cosa è stato provato prima di prenderla e quanto costa.

## Il problema

Fino alla 0.1.x OLaSS-OS usa GNOME Remote Desktop. Funziona, ma pone tre limiti:

- **Solo GNOME.** La versione 2.0 deve funzionare con computer Linux con altri desktop, Windows e macOS.
- **Ciò che manca va cambiato a monte.** La sola visione non copre gli appunti, il puntatore sta dentro il video, H.264 non
  parte sulle GPU Intel recenti. Non distribuiamo mai un GNOME Remote Desktop modificato, quindi ogni correzione aspetta chi lo mantiene.
- **La chiavetta contiene la password del computer**, perché è il portatile a collegarsi.

Usare più portatili insieme è un requisito, e lo è anche poter aggiungere in seguito i tablet (previsti per la 3.0).

## Le possibilità

| Scelta | A favore | Contro |
|---|---|---|
| Restare con RDP | funziona già | solo GNOME, e tre server diversi da trovare per il resto |
| Un protocollo nostro | controllo completo | tre programmi da scrivere, ciascuno con il suo monitor virtuale |
| OpenDisplay | programmi per Linux, Windows e macOS, app per tablet, libreria del protocollo in Rust | nessuna cifratura nella versione rilasciata; il supporto a Linux è giovane |

OpenDisplay ha anche la direzione che vogliamo: lo schermo aspetta, il computer si collega, e sulla chiavetta non va nessuna password.

## Cosa è stato provato

La versione 1.37.1, con ricevitori software in container sul computer stesso, quindi senza wifi né un portatile vero. Codifica x264 su un
Intel Core Ultra 9 275HX.

| | 1280x800 | 1920x1080 |
|---|---|---|
| Fotogrammi al secondo (video di prova a 60 fps) | 48-50 | 48 |
| CPU del computer, di un core | 48% | 85% |
| Codifica, mediana | 1,8 ms | 2,7 ms |
| Dalla cattura alla decodifica, mediana | 2,4-3,0 ms | 4,2-4,5 ms |
| Lo stesso, il 5% più lento | 3,6-9,4 ms | 7,3-7,6 ms |

- Due schermi insieme hanno funzionato su GNOME, e togliendone uno l'altro è rimasto. Con il portatile collegato nello stesso momento tramite
  GNOME Remote Desktop erano tre.
- A schermo fermo la CPU era allo 0%.
- Perché arrivino 48 fotogrammi e non 60 non è stato indagato. Non è la codifica.

## La decisione

Il 23 dicembre 2026 l'autore ha scelto OpenDisplay per la 2.0.0, a queste condizioni:

1. **La cifratura è obbligatoria.** Il portatile non apre mai la porta non cifrata.
2. **Un codice di sei cifre** la prima volta, poi il portatile viene riconosciuto.
3. **L'input del portatile è spento**, se non lo si permette per quello schermo.
4. **Rust** per ciò che scriviamo noi.
5. **FreeRDP e RDP restano** finché tutto il resto non funziona perfettamente; toglierli non è in programma.

Il progetto è passato a GPL-3.0-only, perché lo sono le librerie Rust di OpenDisplay.

## Cosa abbiamo aggiunto

| Parte | Perché |
|---|---|
| Abbinamento e TLS reciproco | il protocollo rilasciato manda lo schermo non cifrato. Seguiamo la proposta della [pull request 464](https://github.com/peetzweg/opendisplay/pull/464) e abbiamo provato il nostro codice contro il suo, in Swift, nei due versi |
| Un servizio per tutti i portatili, e una finestra | il programma per Linux è un comando per ogni schermo |
| Puntatore separato dal video, su GNOME | lì stava dentro il video |
| Webcam, spegnimento e riavvio | il protocollo non ha messaggi per questo |

## Quanto costa

- **La proposta può cambiare o essere rifiutata.** Tutto ciò che ne dipende sta in una sola crate, `client/secure`.
- **Manteniamo una copia modificata del loro programma**, da aggiornare a ogni loro release. Non è ancora pubblicata: se e
  come offrire le modifiche a OpenDisplay è ancora da decidere.
- **Solo Linux, per ora.** Il loro programma per Windows è una beta che richiede un driver video; quello per macOS è maturo, ma la sua
  cifratura sta nella stessa pull request.

## Stato al 23 dicembre 2026

| Passo | Stato |
|---|---|
| Client, cifratura, abbinamento, identità sulla chiavetta | fatto, provato in container, in una macchina virtuale e su un portatile |
| Lato computer Linux | fatto, provato su GNOME |
| Webcam | fatta; l'ultima correzione è ancora da provare con una webcam vera ([relazione](webcam.it.md)) |
| Spegnimento e riavvio | fatti, provati in una macchina virtuale |
| Due portatili veri insieme | da fare |
| Windows, poi macOS | da fare |
| Rilascio | decide l'autore |
