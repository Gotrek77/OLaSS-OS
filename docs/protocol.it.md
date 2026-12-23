[English](protocol.md) · **Italiano**

# Protocollo

Cosa viaggia tra un computer e un portatile con `SD_CLIENT=opendisplay`. Il codice è in `client/secure/`
(abbinamento, cifratura, canale laterale) e in `client/src/od/` (il lato del portatile).

Lo schermo segue il `PROTOCOL.md` di [OpenDisplay](https://github.com/peetzweg/opendisplay), versione 3 del
protocollo (`pv=3`), e non è ripetuto qui. Abbinamento e cifratura seguono la sezione 11 come proposta nella sua
[pull request 464](https://github.com/peetzweg/opendisplay/pull/464), al commit `3b133f2`. **Non fa parte di nessuna
release di OpenDisplay**, e può cambiare. Il canale laterale è nostro.

## Porte e annunci

Il portatile ascolta, il computer si collega. Tutte le porte sono TCP.

| Porta | Annunciata via mDNS come | Uso |
|---|---|---|
| 9000 | `_opensidecar._tcp` con `sec=1` | OpenDisplay senza cifratura. Annunciata perché i programmi elenchino il portatile, **mai aperta** |
| 9002 | `_od-tls._tcp` | lo schermo: video, puntatore, controllo |
| 9003 | `_od-pair._tcp` | abbinamento |
| 9004 | non annunciata | canale laterale: webcam e spegnimento |

Tutti gli annunci portano `id=` con l'id del portatile; il primo ha anche `pv=`. Il nome è "OLaSS" più il modello del
portatile. Il computer trova il canale laterale due porte dopo l'indirizzo dello schermo collegato.

Di mDNS non ci si fida: chiunque può annunciare qualsiasi cosa. Dice solo dove provare, e decidono le chiavi.

## Abbinamento

I due lati si dimostrano a vicenda di conoscere le stesse sei cifre, senza mandarle, poi si scambiano le chiavi
pubbliche. Chi ascolta o si mette in mezzo non scopre il codice, non può scambiare le chiavi e non può cercare il codice in seguito.

Ogni messaggio è una lunghezza di 4 byte big endian seguita da altrettanti byte di JSON, al massimo 16 KiB.

| # | Da | `type` | Campi |
|---|---|---|---|
| 1 | computer | `pairStart` | `pv` (1), `id`, `name`, `A` |
| 2 | portatile | `pairChallenge` | `id`, `name`, `salt`, `B`; ora il codice è sullo schermo |
| 3 | computer | `pairProof` | `M1`, `spki`, `mac` |
| 4 | portatile | `pairDone` | `M2`, `spki`, `mac`; l'abbinamento è già salvato |
| | portatile | `pairError` | `reason`, e `retryAfter` in secondi se bloccato |

`reason` è uno tra `malformed`, `code`, `expired`, `locked`, `identity`, `unavailable`. `A`, `B`, `salt`, `M1` e `M2` sono
esadecimali; `spki` e `mac` sono in base64.

### Calcoli

SRP-6a con il gruppo a 3072 bit della RFC 5054 (`g` = 5) e SHA-256 come `H`. `|` unisce i byte, e `PAD` riempie un
numero di zeri a sinistra fino a 384 byte.

```text
I  = "opendisplay-pair"          salt = 16 byte casuali, nuovi a ogni tentativo
x  = H(salt | H(I | ":" | codice))
v  = g^x
k  = H(PAD(N) | PAD(g))
A  = g^a                         a, b = 256 bit casuali, nuovi a ogni tentativo
B  = k*v + g^b
u  = H(PAD(A) | PAD(B))
S  = (B - k*g^x)^(a + u*x)       sul computer
S  = (A * v^u)^b                 sul portatile
K  = H(PAD(S))
M1 = H((H(PAD(N)) xor H(PAD(g))) | H(I) | salt | PAD(A) | PAD(B) | K)
M2 = H(PAD(A) | M1 | K)
```

A o B uguali a zero modulo N vengono rifiutati. L'aritmetica con i segreti impiega un tempo costante.

Le chiavi pubbliche sono garantite con una chiave ricavata da `K`:

```text
key = HKDF-SHA256(ikm = K, salt = "OpenDisplay-Pair-v1", info = "identity", 32 byte)
mac = HMAC-SHA256(key, F(role) | F(id) | F(spki))     F(x) = lunghezza di x in 4 byte | x
```

`role` è `sender` per il computer e `receiver` per il portatile, così un messaggio non può essere rimandato a chi l'ha scritto.

### Limiti

| Regola | Valore |
|---|---|
| Un codice vale per | un tentativo, 120 secondi |
| Risposta dopo un codice sbagliato | dopo 1 secondo |
| Blocco | dopo 5 codici sbagliati in 60 minuti |
| Durata del blocco | 5, 10, 20, 40, poi 60 minuti; di nuovo 5 dopo un abbinamento riuscito o un riavvio |
| Tentativi che restano in un giorno | circa 130, su un milione di codici |
| Mentre un computer usa il portatile | l'abbinamento è rifiutato (`unavailable`) |
| Stesso id, chiave diversa | rifiutato |

## Cifratura

TLS 1.3 reciproco sulle porte 9002 e 9004. Il portatile è il server.

- Ogni lato ha una chiave P-256 in un certificato autofirmato. Il certificato è solo un contenitore: autorità,
  nomi e date non vengono guardati.
- Ogni lato accetta solo chiavi pubbliche ricevute in un abbinamento, confrontate byte per byte (`SubjectPublicKeyInfo`). Il
  computer accetta solo la chiave del portatile che vuole raggiungere.
- Le sessioni non vengono mai riprese e il nome del server non viene mandato. Riprenderle salterebbe il controllo, e un
  computer dimenticato potrebbe rientrare.
- TLS 1.2 non è offerto. Non esiste un ripiego su un collegamento non cifrato: quel codice c'è solo nelle build di prova
  (`plain-listener`), e un test controlla che il pacchetto sia costruito senza.

Un collegamento ha 5 secondi per dimostrare chi è, e possono aspettarne al massimo 4. Mentre un computer usa lo schermo gli altri
sono rifiutati; lo stesso computer che si ricollega sostituisce il proprio collegamento vecchio.

## Canale laterale

OpenDisplay non ha messaggi per una webcam né per spegnere il ricevitore, quindi queste funzioni hanno un collegamento loro.
Funziona solo per il computer il cui schermo è attivo, e si chiude con lo schermo. I collegamenti possono essere fino a 4,
e uno alla volta può tenere accesa la webcam.

Un messaggio è un byte di tipo, quattro byte di lunghezza (big endian) e il corpo.

| Direzione | Tipo | Nome | Corpo |
|---|---|---|---|
| portatile → computer | 1 | `CAMERA` | JSON: `name`, `width`, `height`, `fps`. Mandato una volta, se c'è una webcam |
| portatile → computer | 2 | `PICTURE` | un'immagine H.264 (Annex B) |
| portatile → computer | 3 | `GOING` | vuoto: il portatile sta per spegnersi o riavviarsi |
| computer → portatile | 1 | `CAMERA_ON` | vuoto: un programma usa la webcam |
| computer → portatile | 2 | `CAMERA_OFF` | vuoto |
| computer → portatile | 3 | `POWER_OFF` | vuoto |
| computer → portatile | 4 | `RESTART` | vuoto |

- I tipi sconosciuti vengono ignorati, così uno dei due lati può essere più recente.
- Il corpo è al massimo di 1 KiB verso il portatile e di 1 MiB verso il computer. Se è più lungo il collegamento si chiude.
- La prima immagine dopo `CAMERA_ON` è un fotogramma chiave. Su una rete lenta le immagini si saltano **prima** di codificarle,
  quindi ogni immagine che arriva si può decodificare.
- Il computer accetta una webcam con lati pari da 16 a 1920 e da 1 a 60 fotogrammi al secondo. Il portatile offre al massimo
  640x480 a 30.
