# Checklist hardware reale

Livello 3 della verifica (spec `docs/superpowers/specs/2026-12-16-seconddisplay-design.md` §7.3).
Criterio di "finito": checklist completa su almeno un portatile vecchio.

## Lista (spec §7.3, testuale)

- [ ] ethernet tramite router
- [ ] ethernet con cavo diretto (link-local)
- [ ] solo wifi
- [ ] staccare il cavo con il wifi attivo, e il contrario
- [ ] blocco e sblocco dell'host: riconnessione automatica, cursore e fluidità OK
- [ ] webcam visibile sull'host (Snapshot o videochiamata)
- [ ] voce di boot "grafica sicura" (`pixman`)
- [ ] tempo dall'accensione allo schermo, misurato e annotato

Voci aggiunte (non coperte dalla VM):

- [ ] l'host trovato via mDNS come `<host>.local` (nella VM l'indirizzo è forzato con `SD_HOST_ADDR`)
- [ ] uso della CPU del portatile vecchio durante la decodifica (`top` dalla voce Debug)
- [ ] decodifica hardware VAAPI attiva (log di FreeRDP / `top`: CPU bassa con video a schermo)
- [ ] wifi su chip senza firmware nel modloop (Broadcom b43/wl, Intel ipw2x00): annotare se non va
- [ ] il tasto di accensione spegne il portatile
- [ ] chiudere il coperchio non sospende il portatile

Da annotare insieme (punti noti):

- audio solo sull'host, nessuna eco;
- eventuale attesa su "Waiting for uevents" all'avvio a freddo (ora al massimo 15 s);
- dopo il blocco dell'host la chiavetta mostra "Host bloccato o disconnesso — riconnessione…" e si
  ricollega dopo lo sblocco.

## Risultati

| Voce | Modello portatile | Data | Risultato | Note |
|---|---|---|---|---|
| ethernet tramite router | | | | |
| ethernet con cavo diretto (link-local) | | | | |
| solo wifi | | | | |
| staccare il cavo con il wifi attivo, e il contrario | | | | |
| blocco e sblocco dell'host: riconnessione automatica, cursore e fluidità OK | | | | |
| webcam visibile sull'host (Snapshot o videochiamata) | | | | |
| voce di boot "grafica sicura" (`pixman`) | | | | |
| tempo dall'accensione allo schermo, misurato e annotato | | | | |
| audio solo sull'host (nessuna eco) | | | | |
| host trovato via mDNS (`<host>.local`) | | | | |
| uso della CPU durante la decodifica | | | | |
| decodifica hardware VAAPI attiva | | | | |
| wifi su chip senza firmware (Broadcom b43/wl, ipw2x00) | | | | |
| il tasto di accensione spegne | | | | |
| chiudere il coperchio non sospende | | | | |
