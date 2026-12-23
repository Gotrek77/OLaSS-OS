[English](security.md) · **Italiano**

# Relazione tecnica: sicurezza

Dicembre 2026. Cosa è stato esaminato, cosa è stato trovato e cosa nessuno ha ancora guardato. I rischi noti e accettati sono nel
[README](../../README.it.md#rischi-residui-accettati); come segnalare un problema è in [SECURITY](../../SECURITY.it.md).

Tutto questo l'ha fatto l'autore con l'aiuto di strumenti di IA. **Nessun esperto esterno ha esaminato il progetto.**

## Cosa si protegge, e da chi

| Chi | Cosa non deve riuscire a fare | Cosa lo ferma |
|---|---|---|
| Qualcuno sulla stessa rete | vedere lo schermo, usare la webcam, spegnere il portatile | la cifratura, e le chiavi fissate all'abbinamento |
| Qualcuno che si finge il portatile | ricevere l'immagine | il computer accetta solo la chiave conosciuta |
| Qualcuno che si finge il computer | prendersi lo schermo del portatile, o avere la password RDP | chiave conosciuta (OpenDisplay), certificato fissato (RDP) |
| Chi ha una chiavetta persa | cliccare sul computer | l'input del portatile è rifiutato, a meno che "Il suo mouse" sia stato acceso |
| Qualcuno che indovina i codici | abbinarsi | attese fino a un'ora: circa 130 tentativi al giorno su un milione |
| Un computer abbinato | riempire la memoria del portatile, eseguirci programmi | limiti su ogni messaggio; due comandi, spegni e riavvia, e nient'altro |

**Non è protetto:** contro chi ha in mano la chiavetta o il portatile. I file della chiavetta si leggono, e la voce Debug dà una console di root.

## Versioni 0.1.x (17-18 dicembre 2026)

Una revisione del codice, poi un penetration test sulla versione 0.1.0 con il portatile vero. Nulla è stato esaminato oltre alla chiavetta e al computer.

Cosa ha retto:

- avvio normale: nessuna porta TCP aperta su 65535, in IPv4 e IPv6;
- avvio Debug: l'SSH accetta solo la chiave configurata, mai una password;
- l'utente display non può diventare root, e dalla tastiera non si esce dal programma dello schermo;
- il computer rifiuta credenziali sbagliate e versioni vecchie di TLS, e il firewall blocca le reti non consentite.

Cosa è stato trovato:

| Problema | Cosa è stato fatto |
|---|---|
| La "sola visione" di GNOME Remote Desktop non copre gli appunti | documentato; correzione proposta ([merge request 483](https://gitlab.gnome.org/GNOME/gnome-remote-desktop/-/merge_requests/483)) |
| Una sola risposta falsa sulla rete poteva fermare la chiavetta fino al riavvio | riprova ogni 60 s |
| L'SSH era annunciato anche da chiuso | annunciato solo nell'avvio Debug |
| Root aveva una password vuota, anche se nessun accesso ci arrivava | password bloccata |
| La password RDP si vedeva nell'elenco dei processi | passata dallo standard input |
| L'ISO di Alpine era controllata solo contro il suo stesso sito | se ne controlla la firma |

## Versione 2.0: abbinamento, cifratura, canale laterale (23 dicembre 2026)

Revisioni fatte da agenti IA che non avevano scritto il codice: una per abbinamento e cifratura, due giri per il canale di webcam e spegnimento. Nessun
problema di gravità alta. Questi sono stati trovati e corretti:

| Problema | Correzione |
|---|---|
| I codici si potevano indovinare a ritmo costante tutto il giorno | l'attesa cresce, fino a un'ora |
| Un falso portatile poteva far rinunciare il computer a ricollegarsi | riprova dopo 60 s |
| I nomi dalla rete potevano contenere caratteri di controllo | tolti |
| Un computer abbinato poteva riempire la memoria del portatile | un limite a ciò che aspetta di essere gestito |
| Durante l'abbinamento un computer poteva prendersi l'id di un altro | rifiutato se la chiave è diversa |
| Root leggeva un file che l'utente display poteva sostituire con altro | limiti di tempo e dimensione, e solo due parole conosciute |
| Il comando di spegnimento poteva essere letto a metà | scritto in un solo passo |

Abbinamento e cifratura sono stati provati anche contro il codice Swift della proposta che seguono, nei due versi, e con codici sbagliati, codici
scaduti, chiavi scambiate, computer sconosciuti e collegamenti non cifrati. L'immagine finale è stata provata in una macchina virtuale: codice sbagliato rifiutato,
codice giusto accettato, ricollegata da sola dopo un riavvio improvviso.

### Un errore trovato usandolo

Il 23 dicembre 2026 un portatile spento risultava "da abbinare di nuovo". Il computer l'aveva cercato sulla rete e, non trovandolo,
aveva provato con un altro portatile. La cifratura ha rifiutato quello sbagliato, come deve: non gli è arrivata nessuna immagine. Ora un portatile assente risulta semplicemente assente.

## Non esaminato

- L'attesa crescente dopo i codici sbagliati, la finestra sul computer e il nuovo tentativo dopo 60 s: scritti dopo la revisione dell'abbinamento.
- Le correzioni successive all'orologio della webcam e alla scelta dell'indirizzo.
- Il codice di OpenDisplay, e le librerie usate.
- La proposta stessa (pull request 464), che il suo progetto non ha ancora revisionato.
- Il portatile con la versione 2.0 non è stato sottoposto a un penetration test su hardware vero.
