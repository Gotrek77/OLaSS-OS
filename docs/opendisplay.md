**English** · [Italiano](opendisplay.it.md)

# Using OLaSS-OS with OpenDisplay

How to use a stick written with `--client opendisplay`: the laptop is paired once with a code, then the
computer finds it by itself every time it is on.

> **In development, not released.** The program for the computer is a modified copy of
> [OpenDisplay](https://github.com/peetzweg/opendisplay) that is not published yet, so today you cannot
> get it. This page describes how it works, for when it is.

## What you need

| | Tried | Not tried |
|---|---|---|
| Computer | GNOME 51.2 on Wayland | KDE Plasma, Sway, Hyprland, X11: the code comes from OpenDisplay |
| Laptop | HP Pavilion dv6700 (2008), virtual machines | anything else |
| Network | the same wifi for both | cable |

Windows and macOS computers are planned, and not started. The computer and the laptop must be on the same
network, and mDNS must work there. The laptop opens the ports; the computer opens none.

## On the laptop

1. Write the stick with `./write-stick.sh --client opendisplay`. `host-setup.sh` is not needed.
2. Boot the laptop from it. It shows its name and "pair it from the computer".
3. After pairing, wait a few seconds before pulling the stick out: the pairing is saved on it. If the stick
   is already out, the pairing lasts until the laptop is switched off, and the screen says so.

One stick can start several laptops: it keeps one identity for each. Writing it again keeps them too.

## On the computer

The program is installed for one user, without root, by `install-olass-host.sh`. It adds the service
`olass-host`, which starts with the desktop, and the application **OLaSS**. `install-olass-host.sh --remove`
takes them away and keeps the pairings.

To pair a laptop:

1. Open OLaSS and press "Pair…" next to the laptop.
2. The laptop shows six digits and the name of your computer. Type them within two minutes.

From then on it connects by itself. When it does, a notification says that the laptop is now a screen of
this computer: if you did not switch it on, somebody else has the stick.

### The window

| Control | What it does | At first |
|---|---|---|
| Connect | connects this laptop whenever it is on | on |
| Its mouse | lets the screen move the pointer, click and scroll on the computer. OLaSS laptops never do it, so leave it off: on, it would only help somebody who has your stick | off |
| Its webcam | offers the laptop's webcam to the programs of the computer | off |
| Graphics card | makes this laptop's video on the computer's graphics card (VA-API, Intel or AMD) instead of the CPU; if the card cannot, the CPU does it. Tried on one Intel card, not on a real laptop yet | off |
| Turn off or restart | asks for confirmation, then turns the laptop off or restarts it. Only while it is connected | |
| Forget this laptop | removes the pairing on this computer | |

| State | Meaning |
|---|---|
| Not paired | it is on, and this computer does not know it |
| Ready | it is on and paired, not connected at this moment |
| Connected | it is a screen of this computer |
| In use by another computer | a laptop serves one computer at a time |
| Pair it again | the laptop no longer knows this computer |
| Off, or on another network | it does not answer |

The window is in Italian if the desktop is, otherwise in English, errors included. The terminal and the log are in English.
An error that the window does not know appears in English, as it is.

### The same from a terminal

```sh
od-sender olass list                         # laptops on the network and paired ones
od-sender olass pair [LAPTOP]                # asks for the code
od-sender olass set LAPTOP --camera on       # also --auto, --input and --gpu, on or off
od-sender olass set LAPTOP --position auto-left   # auto-right, auto-up, auto-down or X,Y
od-sender olass power LAPTOP restart         # or off
od-sender olass forget LAPTOP
```

`LAPTOP` is the name, a part of it, or the id. The settings are in `~/.config/olass/screens.json`; the
computer's key and the pairings are in `~/.config/olass/host.json`, which is secret.

## Several laptops

Pair them one by one: each is a screen of its own, with its own settings. Each connection is a separate
process, so a problem with one does not touch the others. Where you put a screen in the desktop's display
settings is remembered for each laptop. This was tried with two virtual laptops, not yet with two real ones.

## The webcam

Turn on "Its webcam", then choose the camera named after the laptop in the program that needs it. The webcam
is on only while a program uses it, up to 640x480 at 30 frames per second, without sound.

GNOME's Camera also turns it off while its window is not visible. Programs see it through PipeWire. Those that only read `/dev/video*` do not see it.

## Turning a laptop off or restarting it

- **Turn off**: to use it again you must press its power button, with the stick in.
- **Restart**: put the stick back in first. Without it the laptop starts its own system.

## Messages on the laptop

| Message | Meaning | What to do |
|---|---|---|
| *name* — pair it from the computer | no computer is paired yet | press "Pair…" in OLaSS |
| Pairing code: 123 456 (*computer*) | a computer asks to pair | type it there, only if you started it |
| *name* — waiting for the computer… | paired, no computer connected | is the computer on, with "Connect" on? |
| No network — plug in the cable or check the wifi | no address on the network | check the cable, or write the stick again with the right wifi |
| Paired until this laptop is switched off: the stick was not there to save it | the pairing could not be saved | put the stick back in: it is saved by itself |
| No usable screen for OLaSS on this boot | this boot entry does not run the OpenDisplay client, or the client found no usable screen | choose the first entry, "OLaSS-OS" |

## Problems

| What you see | What to check |
|---|---|
| The laptop is not in the list | same network? Some wifi networks (guest ones) keep devices apart |
| "wrong code" | ask for a new code: every attempt has its own |
| "too many wrong codes" | wait for the time shown. It grows from 5 minutes to an hour |
| "pairing is not possible now" | a computer is using that laptop: disconnect it first |
| It does not connect by itself | `journalctl --user -u olass-host` on the computer |

## Limits

- The picture is always H.264. A laptop that cannot decode it, on the GPU or in software, shows nothing.
- On a laptop without a hardware pointer, moving the mouse slows the video: in a virtual machine from 60
  to about 24 frames per second.
- On KDE the pointer stays inside the video: showing it apart is written but has not been tried, so it is off.
- If you rearrange the monitors while a laptop is away, it may come back in another place.
- No sound: it stays on the computer.
- A stick already paired with a computer cannot be prepared yet.
