# Sicurezza

*[English](SECURITY.md)*

## Segnalare una vulnerabilità

Per un problema di sicurezza **non aprire una issue pubblica**. Segnalalo in privato: su GitHub apri la
scheda **Security** di questo repository e scegli **Report a vulnerability**. La segnalazione la vedete
solo tu e il manutentore.

Indica quello che puoi: la versione di OLaSS-OS (`VERSION`, o la schermata di stato di una chiavetta con FreeRDP; per il branch, il commit),
cosa hai fatto, cosa è successo e come qualcuno potrebbe approfittarne.

OLaSS-OS è mantenuto da una persona nel tempo libero. Aspettati una prima risposta entro una o due
settimane; quando la correzione è pubblicata, la segnalazione diventa un avviso pubblico, con il tuo nome
se lo desideri.

## Cosa è compreso

- La chiavetta: il suo sistema, `sd-client`, `sd-identity`, `sd-power`, la gestione della rete, le voci di
  avvio.
- `olass-client` (`client/`): cosa fa con i dati che arrivano dalla rete, dal computer e da una webcam.
- Abbinamento e cifratura (`client/secure/`), descritti in [Protocollo](docs/protocol.it.md).
- Il lato host: `host/host-setup.sh` (certificato, password, regole del firewall) e `write-stick.sh`.
- La build: `build-freerdp.sh`, `build-stick.sh` e ciò che mettono nell'immagine.

I problemi di GNOME Remote Desktop, FreeRDP, OpenDisplay o Alpine Linux in sé vanno segnalati a quei progetti;
diccelo comunque se OLaSS-OS li peggiora. Il README elenca i rischi già noti e accettati ("Rischi
residui"); un modo per peggiorarne uno è una segnalazione benvenuta. Cosa è stato esaminato finora, e
cosa no, è nella [relazione sulla sicurezza](docs/reports/security.it.md).

## Versioni supportate

Solo l'ultima release riceve correzioni. La versione 2.0 è in sviluppo e non è rilasciata: le segnalazioni
sul suo branch sono comunque benvenute.
