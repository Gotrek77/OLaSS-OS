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

Da annotare insieme (punti noti):

- audio solo sull'host, nessuna eco;
- eventuale blocco di ~2 minuti su "Waiting for uevents" all'avvio a freddo;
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
