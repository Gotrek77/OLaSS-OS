# Sicurezza

*[English](SECURITY.md)*

## Segnalare una vulnerabilità

Per un problema di sicurezza **non aprire una issue pubblica**. Segnalalo in privato: su GitHub apri la
scheda **Security** di questo repository e scegli **Report a vulnerability**. La segnalazione la vedete
solo tu e il manutentore.

Indica quello che puoi: la versione di OLaSS-OS (`VERSION`, o la schermata di stato della chiavetta),
cosa hai fatto, cosa è successo e come qualcuno potrebbe approfittarne.

OLaSS-OS è mantenuto da una persona nel tempo libero. Aspettati una prima risposta entro una o due
settimane; quando la correzione è pubblicata, la segnalazione diventa un avviso pubblico, con il tuo nome
se lo desideri.

## Cosa è compreso

- La chiavetta: il suo sistema, `sd-client`, la gestione della rete, le voci di avvio.
- Il lato host: `host/host-setup.sh` (certificato, password, regole del firewall) e `write-stick.sh`.
- La build: `build-freerdp.sh`, `build-stick.sh` e ciò che mettono nell'immagine.

I problemi di GNOME Remote Desktop, FreeRDP o Alpine Linux in sé vanno segnalati a quei progetti;
diccelo comunque se OLaSS-OS li peggiora. Il README elenca i rischi già noti e accettati ("Rischi
residui"); un modo per peggiorarne uno è una segnalazione benvenuta.

## Versioni supportate

Solo l'ultima release riceve correzioni.
