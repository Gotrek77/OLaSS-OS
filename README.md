**English** · [Italiano](README.it.md)

# OLaSS-OS

**Old Laptop as Second Screen.**

A bootable USB stick (Alpine, diskless) that turns an old laptop into the **second screen** of a GNOME
(Wayland) laptop, just like an HDMI monitor:

- boot the old laptop from the stick → a new monitor appears on the host, at the resolution of its
  panel;
- switch it off or unplug it → the monitor disappears and GNOME moves the windows back to the main screen;
- if the old laptop has a webcam, the host sees it as a second camera.

It uses `gnome-remote-desktop` (RDP, `extend` mode) on the host and FreeRDP on the stick.
View only: the old laptop's keyboard and touchpad are ignored. No audio. No SSH (except on the Debug
boot, see below).

## Version 2.0, in development

This branch (`feature/v2-rust-client`) is the work towards 2.0.0. It is **not released**: the last
release is the one in [Releases](https://github.com/Gotrek77/OLaSS-OS/releases), and `main` describes it.

What is new here is the program that shows the picture on the old laptop. The stick now holds three
ways to do it, chosen when the stick is written (`--client`, see [step 3](#3-write-the-stick)):

| `--client` | Program on the laptop | Computer side | State |
|---|---|---|---|
| `freerdp` (default) | FreeRDP | GNOME Remote Desktop | as in the released versions |
| `olass` | `olass-client`, ours, in Rust | GNOME Remote Desktop | works; tried on one laptop and in a VM |
| `opendisplay` | `olass-client` too | `od-sender`, our modified copy of [OpenDisplay](https://github.com/peetzweg/opendisplay) | works on GNOME with one real laptop. **The computer side is not published yet**, so today only the author can use it |

With `opendisplay` the laptop is paired with a six-digit code, everything travels encrypted, one
computer can use several laptops, and it can use their webcams and turn them off. It is the way
2.0.0 is going to be built on; Windows and macOS computers are planned and not started.

## Documentation

- [Using it with OpenDisplay](docs/opendisplay.md): pairing, the window on the computer, webcam, problems
- [Architecture](docs/architecture.md): the parts of the stick and how they work together
- [Protocol](docs/protocol.md): pairing, encryption and the webcam channel, byte by byte
- [Development](docs/development.md): building, testing, measuring, and how these documents are kept
- [Hardware checklist](docs/hardware-checklist.md): what has been tried on real laptops
- Technical reports: [performance](docs/reports/performance.md), [why OpenDisplay](docs/reports/opendisplay.md),
  [webcam](docs/reports/webcam.md), [security](docs/reports/security.md)

The rest of this page is about GNOME Remote Desktop (`freerdp` and `olass`), unless it says otherwise.

## Host requirements

- GNOME 51 or later on Wayland, with `gnome-remote-desktop` 51 (`grdctl`), NetworkManager (`nmcli`),
  `openssl`. Tested with GNOME 51.2 and `gnome-remote-desktop` 51.1; older versions may work but
  have not been tried.
- `ufw` active with the `deny (incoming)` policy (`host-setup.sh` stops if it is not).
- A host name made only of lowercase letters, digits and `-` (e.g. `mydesktop`): the stick looks it up
  as `<hostname>.local` via mDNS (avahi), so mDNS must work on the network.
- To build and write: an x86_64 PC with KVM (the builds run in a throw-away Alpine VM), QEMU, `mtools`,
  `e2fsprogs` (`debugfs`), `curl`, `gnupg` (`gpgv` checks the Alpine ISO's signature), `openssl`,
  `dosfstools`, GNU `tar`. For `test-vm.sh`: QEMU, `socat`, `mtools`, `gdbus` (GLib);
  `edk2-ovmf` optional (only to try UEFI boot by hand).
- You do not need to collect these by hand: `build-freerdp.sh`, `build-stick.sh`, `test-vm.sh` and
  `write-stick.sh` check what they need when they start, and print the install command for your
  distribution (Debian/Ubuntu, Fedora/RHEL, Arch, openSUSE and their derivatives). Without KVM they say
  why. The package names are checked on Debian, Ubuntu, Fedora, Arch and openSUSE; the whole build has been run only on an Arch-based
  distribution (CachyOS).

## 1. Set up the host (once)

Not needed for a stick written with `--client opendisplay`.

```sh
sh host/host-setup.sh --lan 192.168.1.0/24@wlan0 [--lan CIDR@IFACE ...]
```

As a normal user: it asks for the sudo password when needed. Without `--lan` it lists the current
subnets and asks which ones to allow.

- Enables grd in `extend` mode, view-only, with its own TLS certificate and a random 32-character
  password; opens port 3389 in `ufw` only from the given LANs.
- The direct cable (link-local `169.254.0.0/16`) is allowed automatically on the wired interfaces.
  The rules on wired interfaces use `en+` (every interface whose name starts with `en`): a USB adapter
  changes name when it changes port, and one plugged in after `host-setup.sh` works as well.
- Writes `~/.config/olass/sd.conf` (mode 600): host, user, password, certificate fingerprint.
  This is the file that ends up on the stick.
- Running it again **replaces** the allowed LANs: list again all the ones you want.
- `--dry-run` shows what it would do without touching anything.
- `--rotate` generates a new certificate and a new password (e.g. lost stick): then **write the stick
  again**, the old one no longer connects.

If you change the host name: run `host-setup.sh` again, then write the stick again (the stick looks for
`<hostname>.local`).

## 2. Build the image

```sh
./build-freerdp.sh   # once, and after a change in client/: custom FreeRDP and olass-client → build/repo/
./build-stick.sh     # → build/olass-os.img and build/SOURCES.txt
```

Both start a throw-away Alpine VM in QEMU/KVM; they never write to a real disk.

## 3. Write the stick

```sh
sudo ./write-stick.sh            # the only USB stick attached
sudo ./write-stick.sh /dev/sdX   # when there is more than one
sudo ./write-stick.sh --client olass   # choose the client: freerdp, olass or opendisplay
```

(Started without `sudo`, it restarts itself with `sudo`.)

- `--client` is saved as `SD_CLIENT` in the stick's `sd.conf`. Without it the line in the host's
  `~/.config/olass/sd.conf` counts, and without that `freerdp`. The summary shows the client before
  you confirm.
- `--client opendisplay` needs no host configuration, and leaves the host's name and password out of the
  stick. To keep FreeRDP as a fallback on such a stick, put `SD_CLIENT=opendisplay` in the host's
  `sd.conf` instead of using the option.
- Accepts only whole USB disks up to 300 GB, not mounted by the system, without encrypted volumes, LVM
  or RAID.
- Shows model, size, serial number and partitions, then asks you to type the confirmation word
  (`WRITE` in English, `SCRIVI` in Italian) to go on. **Everything on the stick is erased**, except the
  pairings of the laptops (`opendisplay`), which are read first and put back.
- Asks the stick's language (see [Languages](#languages)); Enter keeps the desktop's language.
- Then asks the wifi name and password; empty name = cable only. Name up to 32 bytes; WPA password of
  8 to 63 printable ASCII characters, without quotes `"`. Open networks (no password) are not
  supported.
- Right before writing it checks again that the stick is the same one and is not mounted elsewhere.
- Writes the image plus `sd.conf` (host + language + wifi), reads it back to check and ejects the stick.

To be done again after every `host-setup.sh --rotate`, and after a change of wifi or host name.

## 4. Use it

Boot the old laptop from the stick. Boot menu (3 s; with a picture on BIOS machines, plain on UEFI):

| Entry | When |
|---|---|
| **OLaSS-OS** (default) | normal use |
| **Safe graphics** (`sd.safe`) | broken graphics or GPU acceleration that does not work: same video driver, software rendering (`pixman`) instead of OpenGL |
| **Debug** (`sd.debug`) | root console on tty1 (and on the serial port) to find out what is wrong (logs in `/var/log/messages`) |

"Safe graphics" and "Debug" always use FreeRDP. A stick with only OpenDisplay has no FreeRDP
configuration: there these two entries show "No usable screen for OLaSS on this boot" and no picture
from the computer. Debug still gives its console and SSH.

SSH access on the Debug boot (only there, only with a key, never with a password): if
`~/.config/olass/debug_ed25519.pub` exists (or the file named by `SD_DEBUG_KEY`), `write-stick.sh`
copies it to the stick. Create the key once: `ssh-keygen -t ed25519 -N '' -f ~/.config/olass/debug_ed25519`.
Connect: `ssh -i ~/.config/olass/debug_ed25519 root@olass.local` (the stick's host key
changes at every boot). `ethtool` and `lspci` are there to diagnose the network.

Network: ethernet first (DHCP; without DHCP, link-local with `zcip` for the direct cable), wifi only if
the cable has no link. On the direct cable the stick keeps asking for DHCP in the background: if a
router shows up, it takes that address too. Then the stick looks for `<hostname>.local` and connects by
itself.

After boot, in the background, the stick copies the kernel modules and firmware to RAM (modloop,
~320 MB; only if at least 512 MB stay free) and unmounts itself: "You can remove the stick now" shows up
for a few seconds over the extended screen, and the line stays on the status screen. From then on the
stick can be pulled out. If something goes wrong, the stick stays in use as before
(`grep sd-toram /var/log/messages`).

The power button switches the laptop off; closing the lid does not suspend it.

### Messages on the stick's screen

Shown in the stick's language; the English text is listed here.

| Message | Meaning | What to do |
|---|---|---|
| Starting… | the stick is booting, `sd-client` has not written the state yet | wait a few seconds |
| No network — plug in the cable or check the wifi | no interface has an IPv4 address (neither DHCP nor link-local `169.254.x.x`) | plug in the cable or check the wifi SSID/password (write the stick again). Retries by itself every 3 s |
| Looking for *host*.local… | network ok, the host does not answer over mDNS | is the host on and on the same network? avahi running on the host? Retries every 3 s |
| Connecting to *host*… | found, RDP connection in progress | wait |
| Host locked or disconnected — reconnecting… | session dropped, host screen locked, grd stopped, or no answer at all (a LAN that is not allowed is silently dropped by `ufw` → timeout) | unlock the host; if it never connects, is the LAN among those allowed in `host-setup.sh`? Reconnects by itself (waits 2 → 4 → 8 → 15 s) |
| Host *host* unreachable — retrying… | connection actively refused: usually grd stopped or refusing | is grd running on the host (`systemctl --user status gnome-remote-desktop`)? Retries every 3 s |
| Wrong RDP password — write the stick again | credentials changed on the host | write the stick again with `write-stick.sh`. Retries every 60 s |
| Host certificate changed — write the stick again | the host does not have the expected certificate (rotation, a different host, or somebody on the LAN impersonating it) | write the stick again. Retries every 60 s, never sending the password to a host with another certificate |
| Invalid stick configuration — write it again | `sd.conf` missing or malformed | run `host-setup.sh` again if needed, then write the stick again |

The messages of a stick for OpenDisplay are in [its own page](docs/opendisplay.md#messages-on-the-laptop).

## Languages

Every message for the user (host scripts, `write-stick.sh`, the stick's screen) comes from a catalog in
`lang/`, one file per language: `en.lang` (default and fallback) and `it.lang`. Each line is
`KEY=text`, where `%s` is replaced by an argument and `%%` is a literal `%`.

- Host scripts use `SD_LANG` if set, otherwise the desktop's locale (`LANG`), otherwise English.
- The stick uses the language chosen in `write-stick.sh`, saved as `SD_LANG` in `sd.conf`.
- A message missing from a catalog is shown in English.

To add a language: copy `lang/en.lang` to `lang/<code>.lang` (two lowercase letters, e.g. `de`),
translate the text after each `=`, then rebuild the image (`./build-stick.sh`) and write the stick.
`sh tests/run.sh` checks that every catalog has the same keys as `en.lang`.

## Tests

```sh
sh tests/run.sh               # unit tests, no dependencies
sh test-vm.sh [--keep]        # integration: the image in QEMU against the host's real grd
sh test-vm.sh --bad-cert      # wrong certificate fingerprint: the stick must never connect
sh test-vm.sh --client olass  # the same checks with olass-client
sh test-vm.sh --measure=60    # then measure the client's CPU and memory for 60 s
```

`test-vm.sh` needs `host-setup.sh` already done and an active GNOME session; it stops and restarts
`gnome-remote-desktop`. Do not lock the screen during the checks. With `--keep` the VM stays connected
until Enter, for manual checks. `--bad-cert` does not stop grd and must not make any monitor appear.
There is no `test-vm.sh` for OpenDisplay yet. The tests of the Rust code are in
[Development](docs/development.md#tests).

## To be checked on real hardware

Full checklist in [docs/hardware-checklist.md](docs/hardware-checklist.md). Known points to
watch:

- audio must stay on the host only (no echo);
- on some cold boots the boot hung for ~2 minutes on "Waiting for uevents": the wait is now capped at
  15 s, to be confirmed;
- the old laptop's webcam visible on the host;
- locking the host → "Host locked or disconnected", reconnection after unlocking.

## Residual risks (accepted)

- `sd.conf` on the stick (FAT partition) holds the RDP password and the wifi password in clear text:
  whoever finds the stick can read them. Lost stick → `host-setup.sh --rotate` and write a new one
  (change the wifi password too if needed).
- Port 3389 is open from `169.254.0.0/16` on every wired interface of the host, including those plugged
  in later (the direct cable needs it).
- A LAN allowed on a wired interface is accepted on all wired interfaces (`en+`), not only on the chosen
  one; wifi interfaces stay bound to their name.
- A public network (e.g. wifi) using the same subnet as an allowed LAN, on the same interface, reaches
  port 3389.
- Physical access to the laptop is full access: the "Debug" boot entry gives a root console (and SSH
  with the key from `write-stick.sh`), on the screen and on the serial port. On a normal boot there is
  no console at all, and root's password is locked, so no login prompt opens it. The stick and the
  laptop it runs on are as trusted as the person holding them.
- `host-setup.sh` replaces any RDP credentials and certificate already set in GNOME Remote Desktop.
- Anyone on the LAN can answer the stick's mDNS lookup. The pinned certificate stops FreeRDP before it
  sends the password; meanwhile the stick shows "Host certificate changed" and tries again every 60 s.
- **View-only does not cover the clipboard.** Whoever has the stick's credentials (a lost stick) and is
  on an allowed network can connect with any RDP client and **read and write the host's clipboard**;
  the audio channel is offered too (playback not verified). GNOME Remote Desktop has no setting to
  turn the clipboard off; a fix is proposed upstream
  ([gnome-remote-desktop!483](https://gitlab.gnome.org/GNOME/gnome-remote-desktop/-/merge_requests/483)). The stick itself never asks for the clipboard (`-clipboard`). In extend
  mode a second client did not drop the stick's session, so it most likely gets a virtual monitor of
  its own rather than your main screen: an extra monitor in GNOME's display settings would be the
  sign (not verified). A lost stick means `host-setup.sh --rotate`, now.

With `--client opendisplay` these are different:

- The stick holds no computer name or password, but it holds the **private key of each laptop** it has
  started (`olass/*.json`, readable like the rest) and the wifi password. Whoever finds it can pretend
  to be that laptop and receive what you put on that screen. They cannot act on your computer while "Its
  mouse" is off, as it is at first: with it on they could move the pointer, click and scroll. Leave it off.
  Lost stick → "Forget this laptop" in the window on the computer, and change the wifi password.
- Anyone on the network can ask a free laptop to pair: it shows a code with a name chosen by whoever
  asks. Without reading the laptop's screen they have to guess, and the waits after wrong codes keep
  that to about 130 tries a day out of a million. Type a code only if you started the pairing.
- The computer that is using a laptop as its screen can turn on its webcam and turn it off or restart it.
- The encryption follows a proposal to OpenDisplay that its project has not accepted yet
  ([pull request 464](https://github.com/peetzweg/opendisplay/pull/464)). It may change, and then
  laptops and computers would have to be updated together.

The pinned certificate, the random 32-character password, the firewall and view-only mode (no
keyboard or mouse) remain as protection.

## Known limits

These are about GNOME Remote Desktop; the limits of OpenDisplay are in
[its own page](docs/opendisplay.md#limits).

- **Windows go back to the main screen** whenever the session drops (host locked, network change):
  every reconnection creates a new virtual monitor, which GNOME does not recognise as the old one.
  Drag them back.
- **The host's automatic screen lock** ends the session: with GNOME's default, the second screen goes
  blank after 5 minutes without keyboard or mouse on the host, even while you are watching it.
  If that is a problem, raise the delay in GNOME's Power settings, or
  `gsettings set org.gnome.desktop.session idle-delay 900` (seconds).
- **Alt+Tab lists the windows of every monitor**, the second screen included: that is GNOME. Click a
  window to bring it forward on its own screen, or use a GNOME extension that limits the switcher to
  the current monitor.
- **The stick talks to one network at a time** (the cable if it has a link, otherwise the wifi). The
  host's firewall must allow the network of that path: a cable plugged straight into the host's port
  shared by NetworkManager ("shared", `10.42.0.0/24`) needs that network chosen in `host-setup.sh`,
  otherwise the stick shows "Host locked or disconnected" forever.
- On the test laptop (4 GB), FreeRDP grew to about 1.7 GB of memory after a few minutes of full-screen
  video. A laptop with 2 GB may run out of memory: to be measured. `olass-client` stayed at 108-125 MB
  on the same laptop ([performance](docs/reports/performance.md)).
- **With `olass` or FreeRDP the pointer is part of the video**, because GNOME draws it there: it moves at
  the pace of the frames.
- **On computers with a recent Intel GPU** (Meteor Lake and later) GNOME Remote Desktop 51.1 cannot encode
  H.264 and falls back to RemoteFX, which costs an old laptop much more
  ([issue 384](https://gitlab.gnome.org/GNOME/gnome-remote-desktop/-/work_items/384)).

## Layout

- `alpine/` — Alpine's release signing key, to check the ISO the builds start from
- `bench/` — the CPU and memory sampler that `test-vm.sh --measure` uses
- `client/` — `olass-client`, in Rust; `client/secure/` is the pairing and encryption, shared with the
  computer side; `client/art/` the source of the pictures
- `docs/` — the documents listed above
- `host/` — host setup
- `lang/` — message catalogs (one file per language) and their loader
- `stick/` — the stick's content (apkovl, `sd-client`, `sd-identity`, `sd-power`, network, boot entries)
- `tests/` — unit tests in shell, and the check that the documents match in both languages

The `sd` prefix (`sd-client`, `sd.conf`, `SD_*`) stands for "second display", the project's first name.

## Releases

The version lives in `VERSION` ([semver](https://semver.org): PATCH for fixes, MINOR for features,
MAJOR for changes that need the host set up or the stick written again). Each release is a git tag
`v<VERSION>`. The stick shows its version on the status screen; `olass-client` adds the
commit it was built from, e.g. `0.1.5 (6fab615)`.

Release steps: bump `VERSION` and commit, run `./build-freerdp.sh` and `./build-stick.sh`, tag
`v<VERSION>`, and attach to the GitHub release `build/olass-os.img`, `build/SOURCES.txt` and
`build/repo/olass-client-vendor.tar.gz`, the source of the Rust crates in olass-client.
`SOURCES.txt` points to that asset by URL and sha256, so it must be published with exactly the
bytes of the same build.

## License

[GPL-3.0-only](LICENSE) © 2026 [Giuseppe Patanè](https://www.pataneconsulting.com/). Free software: use it, study it, share it and change it under the terms of the GNU General Public License, version 3 only. It comes with no warranty.

### H.264 patents

The stick decodes H.264 video with free software as Alpine Linux builds it: for `olass-client`, the GPU's own decoder through VA-API when there is one and OpenH264 (BSD-2-Clause) otherwise; for FreeRDP, OpenH264 and FFmpeg. Cisco's patent licence for OpenH264 covers only the binaries Cisco itself distributes, not these builds. H.264 is covered by patents in some countries: if you give sticks to other people, check whether you need a licence where you live. Without a decoder `olass-client` still works with GNOME Remote Desktop, with the RemoteFX codec; with OpenDisplay it shows nothing, because H.264 is the only codec there. The laptop's webcam is encoded in H.264 too, with OpenH264.

### Giving a stick to someone else

The stick carries Alpine Linux packages, some under the GPL (the Linux kernel, busybox and more).
Whoever gives a stick or the image to someone else conveys those binaries, and must offer their
source. Every image lists it in `SOURCES.txt`, at the root of the stick and in `build/`: the
version, licence and Alpine aports commit of each package, how our FreeRDP is rebuilt, and the
Rust crates in olass-client, whose source is the release asset `olass-client-vendor.tar.gz`
(URL and sha256 in `SOURCES.txt`; `build/repo/` after your own build).

- Give `SOURCES.txt` along with the stick or the image.
- Provide the source too: with the stick, or with a written offer, valid for at least three years,
  to provide it (GPL-2.0 section 3, GPL-3.0 section 6).
- Alpine takes old versions off its servers in time: if you hand out sticks, keep your own copy of
  the source, `olass-client-vendor.tar.gz` included.
