**English** · [Italiano](hardware-checklist.it.md)

# Real hardware checklist

Level 3 of the verification, after the unit tests and `test-vm.sh`: what only a real laptop can show.
"Done" criterion: checklist complete on at least one old laptop.

## List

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

With OpenDisplay (`--client opendisplay`, version 2.0 in development):

- [ ] pairing with the code, then reconnection without it after a restart
- [ ] pairings kept when the stick is written again
- [ ] full-screen video with the mouse moving: smoothness and CPU of the laptop
- [ ] webcam in GNOME's Camera and in a video call in the browser; its light goes off when the program is closed
- [ ] turn off and restart from the window on the computer
- [ ] picture of the boot menu on a BIOS, and of the waiting screen
- [ ] two real laptops together, one hour
- [ ] one hour without interruptions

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
| wifi only | HP Pavilion dv6700 | 2026-12-18 | OK | stable session (0.1.0) |
| direct cable, host port in NetworkManager "shared" mode (DHCP) | HP Pavilion dv6700 | 2026-12-18 | OK | another cable than on 12-16: 100 Mbit full duplex, RTT 0.25 ms, 0 errors, so the 12-16 fault was the cable. The `10.42.0.0/24` network must be allowed in `host-setup.sh`. Link-local not tested |
| unplug the cable with wifi active, and the other way round | HP Pavilion dv6700 | 2026-12-18 | OK | on wifi in 3 s; cable plugged back: back on the cable after a 1 s drop |
| lock and unlock the host | HP Pavilion dv6700 | 2026-12-18 | OK | 25 min automatic lock: retries every ~15 s, reconnects on unlock. Cursor and smoothness not checked |
| webcam visible on the host | HP Pavilion dv6700 | 2026-12-18 | OK | "HP Webcam" PipeWire node |
| boot entry "Safe graphics" (`pixman`) | HP Pavilion dv6700 | 2026-12-18 | OK | video playback similar to the default entry |
| time from power-on to screen | HP Pavilion dv6700 | 2026-12-18 | 51.5 s | 11 s to the boot menu, 40.5 s from the menu to the connected display |
| host found via mDNS (`<host>.local`) | HP Pavilion dv6700 | 2026-12-18 | OK | no `SD_HOST_ADDR` on the stick |
| CPU use while decoding | HP Pavilion dv6700 | 2026-12-18 | OK | full-screen YouTube fairly smooth; Core 2 Duo T8100 at 80-90%, 22.5 Mbit/s average on the cable |
| VAAPI hardware decoding active | HP Pavilion dv6700 | 2026-12-18 | n/a | GeForce 8400M GS (G86M) on nouveau: no VP2 firmware, which is not redistributable |
| wifi on chips without firmware | HP Pavilion dv6700 | 2026-12-18 | n/a | this laptop has an Intel 3945ABG |
| closing the lid does not suspend | HP Pavilion dv6700 | 2026-12-18 | OK | session not dropped |
| the power button switches off | HP Pavilion dv6700 | 2026-12-18 | OK | short press, 0.1.1 |
| the status screen shows the version | HP Pavilion dv6700 | 2026-12-18 | OK | "OLaSS-OS 0.1.1"; `/usr/lib/olass/VERSION` = 0.1.1 |
| no SSH advertised over mDNS on a normal boot | HP Pavilion dv6700 | 2026-12-18 | OK | 0.1.1: port 22 closed and no `_ssh._tcp`; in Debug `_ssh._tcp` is advertised again |
| `kernel.sysrq` = 0 and `kernel.kptr_restrict` = 1 | HP Pavilion dv6700 | 2026-12-18 | OK | 0.1.1, read over SSH in Debug |
| "you can remove the stick" popup on top of the extended screen | HP Pavilion dv6700 | 2026-12-18 | OK | 0.1.2, normal boot; status screen shows "OLaSS-OS 0.1.2". With 0.1.1 the popup was covered by FreeRDP's window when the copy to RAM finished first |
| root password locked, Debug access unchanged | HP Pavilion dv6700 | 2026-12-18 | OK | 0.1.3: normal boot connects as before ("OLaSS-OS 0.1.3"); Debug: root field `*`, `login -f root` on tty1, SSH with the key works. tty2-6 ask for a password nobody has |
| RDP password not on any command line | HP Pavilion dv6700 | 2026-12-18 | OK | 0.1.4: FreeRDP gets its arguments on stdin (`/args-from:stdin`, `/cert:deny`); connects to the host as before |
| webcam visible on the host, `--client olass` | HP Pavilion dv6700 | 2026-12-23 | OK | GNOME Snapshot, 640x480 at 24 fps, stops when the program is closed |
| full-screen video, `--client olass` | HP Pavilion dv6700 | 2026-12-23 | OK | smooth, pointer too, with a locally modified GNOME Remote Desktop that is not distributed |
| pairing with the code, `--client opendisplay` | HP Pavilion dv6700 | 2026-12-23 | OK | wifi, from the window on the computer |
| pairings kept when the stick is written again | HP Pavilion dv6700 | 2026-12-23 | OK | reconnected without a code |
| full-screen video with the mouse moving, `--client opendisplay` | HP Pavilion dv6700 | 2026-12-23 | OK | wifi, YouTube: 25-50 fps sent, pointer smooth. CPU of the laptop not measured |
| webcam, `--client opendisplay` | HP Pavilion dv6700 | 2026-12-23 | KO | one picture, then nothing. Cause found and fixed on the computer side: see the next row |
| webcam after the fix, `--client opendisplay` | HP Pavilion dv6700 | 2026-12-23 | OK | GNOME's Camera, wifi, also with full-screen YouTube and the mouse moving; the light goes off when the program stops using it |
| restart from the window, `--client opendisplay` | HP Pavilion dv6700 | 2026-12-23 | OK | back as a screen by itself after 66 s, without a code |
| turn off from the window, `--client opendisplay` | HP Pavilion dv6700 | 2026-12-23 | KO | "is not on the network" while connected: the command searched for the laptop again, and over wifi a search can miss it |
| turn off after the fix, `--client opendisplay` | HP Pavilion dv6700 | 2026-12-23 | OK | the command uses the address of the open connection |
| picture of the boot menu | HP Pavilion dv6700 | 2026-12-23 | OK | BIOS; stick written again, pairing kept |
