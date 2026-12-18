**English** · [Italiano](hardware-checklist.it.md)

# Real hardware checklist

Level 3 of the verification (spec `docs/superpowers/specs/2026-12-16-seconddisplay-design.md` §7.3).
"Done" criterion: checklist complete on at least one old laptop.

## List (spec §7.3, verbatim)

- [ ] ethernet through a router
- [ ] ethernet with a direct cable (link-local)
- [ ] wifi only
- [ ] unplug the cable with wifi active, and the other way round
- [ ] lock and unlock the host: automatic reconnection, cursor and smoothness OK
- [ ] webcam visible on the host (Snapshot or a video call)
- [ ] boot entry "Safe graphics" (`pixman`)
- [ ] time from power-on to screen, measured and noted

Added items (not covered by the VM):

- [ ] host found via mDNS as `<host>.local` (in the VM the address is forced with `SD_HOST_ADDR`)
- [ ] CPU use of the old laptop while decoding (`top` from the Debug entry)
- [ ] VAAPI hardware decoding active (FreeRDP log / `top`: low CPU with video on screen)
- [ ] wifi on chips without firmware in the modloop (Broadcom b43/wl, Intel ipw2x00): note it if it does not work
- [ ] the power button switches the laptop off
- [ ] closing the lid does not suspend the laptop
- [ ] the status screen shows the name with the version (`OLaSS-OS` followed by the content of `VERSION`)

To be noted along the way (known points):

- audio on the host only, no echo;
- any wait on "Waiting for uevents" at cold boot (now at most 15 s);
- after the host is locked the stick shows "Host locked or disconnected — reconnecting…" and connects
  again after unlocking.

## Results

| Item | Laptop model | Date | Result | Notes |
|---|---|---|---|---|
| ethernet through a router | | | | |
| ethernet with a direct cable (link-local) | HP Pavilion dv6700 | 2026-12-16 | KO | link goes up/down every ~2.5 s at 100 Mbit (also in the BIOS menu and with Karaoke OS); stable at 10 Mbit but loses packets (16 ARP sent, 6 received); `align_errors` on both cards → physical fault (cable on pairs 1-2/3-6 or the laptop's socket). `r8169` driver correct (RTL8101e, PHY RTL8201CP). To retry with another cable |
| wifi only | HP Pavilion dv6700 | 2026-12-16 | OK | Intel 3945ABG (`iwl3945`), firmware from the modloop |
| unplug the cable with wifi active, and the other way round | | | | |
| lock and unlock the host: automatic reconnection, cursor and smoothness OK | HP Pavilion dv6700 | 2026-12-16 | OK | while locked FreeRDP exits 147, reconnects by itself on unlock |
| webcam visible on the host (Snapshot or a video call) | HP Pavilion dv6700 | 2026-12-16 | OK | "HP Webcam" in Snapshot; Chrome to be checked after a full reboot |
| boot entry "Safe graphics" (`pixman`) | | | | |
| time from power-on to screen, measured and noted | | | | |
| audio on the host only (no echo) | HP Pavilion dv6700 | 2026-12-16 | OK |  |
| host found via mDNS (`<host>.local`) | | | | |
| CPU use while decoding | HP Pavilion dv6700 | 2026-12-16 | OK | YouTube fairly smooth, a few small stutters |
| VAAPI hardware decoding active | HP Pavilion dv6700 | 2026-12-16 | n/a | NVIDIA GPU: no VAAPI, decoding on the CPU |
| wifi on chips without firmware (Broadcom b43/wl, ipw2x00) | | | | |
| the power button switches off | | | | |
| closing the lid does not suspend | | | | |
