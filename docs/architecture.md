**English** · [Italiano](architecture.it.md)

# Architecture

How the parts of OLaSS-OS work together, on the development branch of version 2.0. How to use it is in the
[README](../README.md); the messages on the network are in [Protocol](protocol.md).

## The whole picture

The stick starts Alpine Linux in memory and runs one program that fills the screen. There are three
combinations, chosen by `SD_CLIENT` in the stick's `sd.conf`:

| `SD_CLIENT` | Who connects to whom | Computer side | Protocol |
|---|---|---|---|
| `freerdp` | the laptop to the computer | GNOME Remote Desktop | RDP |
| `olass` | the laptop to the computer | GNOME Remote Desktop | RDP |
| `opendisplay` | the computer to the laptop | `od-sender olass serve` | OpenDisplay over TLS |

In all three the computer creates a virtual monitor, encodes it as video and sends it; the laptop decodes and
shows it. The laptop never sends keyboard or mouse input.

## From power-on to the picture

```mermaid
flowchart TD
  A[Boot menu] --> B[Alpine starts in RAM]
  B --> C[sd-config: copies sd.conf, prepares the display user]
  C --> D[sd-identity load, only for opendisplay]
  C --> E[sd-net: cable, then wifi]
  D --> F[greetd starts sd-session]
  E --> F
  F -->|olass or opendisplay| G[olass-client]
  F -->|freerdp, Safe graphics, Debug| H[cage with sd-client and FreeRDP]
  G -->|no usable screen, or 5 quick failures| H
  B --> I[In the background: sd-toram, sd-identity watch, sd-power]
```

| Part | Runs as | Task |
|---|---|---|
| `sd-config` | root | copies `sd.conf` from the stick to `/etc/olass`, readable only by root and the display user |
| `sd-net` | root | the cable first, wifi if the cable has no link |
| `sd-identity` | root | gives each laptop its own key, and saves pairings on the stick |
| `sd-power` | root | turns the laptop off or restarts it when `olass-client` asks |
| `sd-toram` | root | copies the kernel modules to RAM, so that the stick can be pulled out |
| `sd-session` | display | chooses the client and starts it again if it ends |
| `sd-client` | display | keeps FreeRDP connected, and turns its exit codes into messages |
| `olass-client` | display | everything on the screen for `olass` and `opendisplay` |

The display user has no shell and no rights beyond video, input devices and the seat. What needs root is done
by the small programs above, which accept as little as possible from it: `sd-power` knows only the words
`poweroff` and `reboot`; `sd-identity` reads the user's file only through that user.

## olass-client

One Rust program that draws directly on the screen (DRM/KMS), without a compositor.

| Module (`client/src/`) | What it does |
|---|---|
| `app` | main loop, reconnection and notices for RDP |
| `session` | RDP with IronRDP: graphics, H.264, pointer, webcam channel, network thread |
| `od` | OpenDisplay: announcement, pairing, session, video, webcam and power |
| `present` | the screen: page flips, hardware pointer, shadow frame |
| `cam` | the webcam (V4L2, YUYV) and its H.264 encoding |
| `status` | the waiting screen: picture, message and version |
| `config`, `i18n`, `logic`, `pin` | `sd.conf`, languages, waits between attempts, pinned certificate |

Three choices explain most of the code:

- **It never reads from the screen's memory.** On old graphics cards that takes up to a second. Pictures are
  composed in RAM, and only what changed is written.
- **The network is read by its own thread**, so the pointer and the answers to the computer do not wait for
  the video.
- **Decoding falls back by itself**: the GPU (VA-API) when there is one, then OpenH264 on the processor. With RDP
  there is a third step, RemoteFX.

### Threads with OpenDisplay

```mermaid
flowchart LR
  P[Computer] -->|9002| N[network]
  P -->|9003| C[pairing]
  P -->|9004| S[webcam and power]
  N -->|H.264| V[decoding]
  N -->|pointer| D[screen]
  V -->|pictures| D
  C -->|code| D
```

The queue in front of the decoder holds at most 30 pictures or 16 MB. If it fills up, it is emptied and the
computer is asked for a key frame. A decoder that falls behind still decodes everything, but shows only the
newest picture, at least one every 100 ms.

## The computer side for OpenDisplay

It is a local copy of OpenDisplay's Linux sender, not published yet, with these additions:

| Part | Task |
|---|---|
| `od-sender olass serve` | the service: one sender process for each paired laptop with "Connect" on |
| `od-sender run --to olass:ID` | one sender: finds the laptop by id, proves both ends, creates the monitor, sends |
| webcam | a PipeWire camera for each laptop, fed only while a program uses it |
| `olass-window` | the window, which runs the same commands as the terminal |

A sender that ends is started again after 10 seconds, or after 60 if the laptop said it does not know the
computer. The laptop's input is refused unless the user allows it. On GNOME the pointer is sent apart from the
video, so moving it does not cost a new picture.

## Identity and pairing

Each laptop has its own P-256 key and id, made the first time it starts from that stick. On the stick they are in
`olass/KEY.json`, where `KEY` is a hash of the machine's UUID, or of its MAC address when there is no UUID. In RAM
the file belongs to the display user; `sd-identity watch` notices when a pairing changes it and writes it back to the
stick, in one step, so that pulling the stick out halfway leaves the old file.

## What the project depends on

| Component | Version | Why pinned |
|---|---|---|
| Alpine Linux | 3.25 | the ISO's signature is checked |
| IronRDP | commit `a150b28` | what we need is not in a release |
| `opendisplay-proto`, `opendisplay-session` | 1.37.1 (`b9a70fa`) | must match the computer side |
| pairing and encryption | our own `client/secure`, after OpenDisplay's pull request 464 (`3b133f2`) | the proposal is not accepted yet |

The project is GPL-3.0-only, like OpenDisplay's Rust libraries.
