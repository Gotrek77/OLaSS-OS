**English** · [Italiano](opendisplay.it.md)

# Technical report: why version 2.0 uses OpenDisplay

December 2026. The decision to build 2.0.0 on the protocol and the senders of
[OpenDisplay](https://github.com/peetzweg/opendisplay), what was tried before taking it, and what it costs.

## The problem

Up to 0.1.x OLaSS-OS uses GNOME Remote Desktop. It works, but it sets three limits:

- **Only GNOME.** Version 2.0 must work with computers running Linux with other desktops, Windows and macOS.
- **What is missing must be changed upstream.** View-only does not cover the clipboard, the pointer is inside the video, H.264 does not
  start on recent Intel GPUs. We never ship a modified GNOME Remote Desktop, so each fix waits for its maintainers.
- **The stick holds the computer's password**, because it is the laptop that connects.

Using several laptops at once is a requirement, and so is being able to add tablets later (planned for 3.0).

## The choices

| Choice | For | Against |
|---|---|---|
| Stay with RDP | already works | GNOME only, and three different servers to find for the rest |
| A protocol of our own | full control | three senders to write, each with its own virtual monitor |
| OpenDisplay | senders for Linux, Windows and macOS, apps for tablets, protocol library in Rust | no encryption in the released version; Linux support is young |

OpenDisplay also has the direction we want: the screen waits, the computer connects, and no password goes on the stick.

## What was tried

Version 1.37.1, with software receivers in containers on the computer itself, so without wifi or a real laptop. x264 encoding on an
Intel Core Ultra 9 275HX.

| | 1280x800 | 1920x1080 |
|---|---|---|
| Frames per second (60 fps test video) | 48-50 | 48 |
| Computer's CPU, of one core | 48% | 85% |
| Encoding, median | 1.8 ms | 2.7 ms |
| From capture to decoded, median | 2.4-3.0 ms | 4.2-4.5 ms |
| The same, slowest 5% | 3.6-9.4 ms | 7.3-7.6 ms |

- Two screens at once worked on GNOME, and taking one away left the other in place. With the laptop connected through GNOME Remote Desktop
  at the same time there were three.
- With nothing moving, the CPU was at 0%.
- Why 48 frames arrive instead of 60 was not looked into. It is not the encoding.

## The decision

On 23 December 2026 the author chose OpenDisplay for 2.0.0, on these conditions:

1. **Encryption is mandatory.** The laptop never opens the unencrypted port.
2. **A six-digit code** the first time, then the laptop is recognised.
3. **The laptop's input is off** unless allowed for that screen.
4. **Rust** for what we write.
5. **FreeRDP and RDP stay** until everything else works perfectly; removing them is not planned.

The project became GPL-3.0-only, because OpenDisplay's Rust libraries are.

## What we added

| Part | Why |
|---|---|
| Pairing and mutual TLS | the released protocol sends the screen unencrypted. We follow the proposal in [pull request 464](https://github.com/peetzweg/opendisplay/pull/464) and tested our code against its Swift code, in both directions |
| A service for all laptops, and a window | the Linux sender is one command for each screen |
| Pointer apart from the video, on GNOME | it was inside the video there |
| Webcam and power commands | the protocol has no message for them |

## What it costs

- **The proposal may change or be refused.** Everything that depends on it is in one crate, `client/secure`.
- **We carry a modified copy of the sender**, to be brought up to date with each of their releases. It is not published yet: whether and
  how to offer the changes to OpenDisplay is still to be decided.
- **Linux only, for now.** Their Windows sender is a beta that needs a display driver; the macOS one is mature, but the encryption for it
  is in the same pull request.

## State on 23 December 2026

| Step | State |
|---|---|
| Client, encryption, pairing, identity on the stick | done, tried in containers, in a virtual machine and on one laptop |
| Linux computer side | done, tried on GNOME |
| Webcam | done; the last fix still to be tried with a real webcam ([report](webcam.md)) |
| Power commands | done, tried in a virtual machine |
| Two real laptops together | to do |
| Windows, then macOS | to do |
| Release | the author decides |
