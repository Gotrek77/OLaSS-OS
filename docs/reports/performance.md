**English** · [Italiano](performance.it.md)

# Technical report: performance of the client

December 2026, development branch of version 2.0. Why `olass-client` exists, what was slow, what fixed it, and what
is still open.

## Summary

- On a 2008 laptop `olass-client` uses about 110 MB of memory where FreeRDP and its helpers use between 0.6 and 1.6 GB.
- With H.264 it also uses a third less processor (66% against 97% of one core). With RemoteFX it does not: 126%
  against about 120%.
- The largest single gain came from never reading the memory of the graphics card: from 0.8 seconds to 17 milliseconds per
  frame.
- A jerky pointer had two causes: on the computer it was drawn inside the video, and on the laptop it waited behind
  the video in the same queue.

**The H.264 and separate pointer results over RDP were obtained with a GNOME Remote Desktop modified by the author, which
is not distributed.** With the official 51.1, computers with a recent Intel GPU send RemoteFX.

## How it was measured

| | |
|---|---|
| Laptop | HP Pavilion dv6700: Core 2 Duo T8100 (2 cores, 2.1 GHz), 4 GB, GeForce 8400M GS, wifi 802.11g, panel 1280x800 |
| Computer | Intel Arrow Lake, GNOME 51.2, GNOME Remote Desktop 51.1 |
| Content | a full-screen YouTube video on the laptop's screen |
| Tool | `sd-measure 60`: average CPU over 60 seconds, as a percentage of one core (two cores make 200%), and memory at the end |

FreeRDP needs Xwayland and a compositor, which are counted with it. The videos were not the same in every session: compare
numbers inside a table, not between tables.

## Results over RDP

| Codec | Client | CPU | Memory | Frames per second |
|---|---|---|---|---|
| RemoteFX | FreeRDP | 119-121% | 1.2-1.6 GB | not measured |
| RemoteFX | `olass-client` | 126% | 114 MB | about 21 |
| H.264 (modified GNOME Remote Desktop) | FreeRDP | 97% | 583 MB | not measured |
| H.264 (modified GNOME Remote Desktop) | `olass-client` | 66% | 108 MB | about 33 |

With an idle desktop, in a virtual machine: 0% for both, 60 MB against 274 MB.

## What was slow, and what changed

RemoteFX on the same laptop, one step after the other:

| Step | Frames per second | Decoding | Drawing |
|---|---|---|---|
| First version | unusable: the session dropped every 20-40 s | 12-70 ms | 0.2-1 s |
| Draw in RAM, never read the card's memory | about 15 | 40.5 ms | 16.8 ms |
| Decode on both cores, build for speed instead of size | about 19 | 26.9 ms | 17.1 ms |
| Acknowledge the frame while it waits for the screen | about 21 | 26.7 ms | 6.7 ms |

### Reading the graphics card

After each page flip the client copied the changed areas from the shown buffer to the next one. On this card those buffers
are in video memory, which the processor writes quickly and reads very slowly. A virtual machine does not show it, because its
"video memory" is ordinary RAM. Now a copy of the screen is kept in RAM, and the card is only written.

### RemoteFX decoding

On identical streams, IronRDP's decoder took from 1.8 to 3.8 times FreeRDP's time (at 1280x800, on the computer: 10.8-18.9 ms per
frame against 2.8-10.4 ms). Most of it is a fixed cost for each 64x64 tile: copies, zeroing and allocations. Two cores and a build
for speed help, but do not close the gap. H.264 avoids the problem.

### Why the computer did not send H.264

GNOME Remote Desktop 51.1 asks the GPU for memory that is at once coherent and cached. Recent Intel GPUs (Meteor Lake, Arrow
Lake) have no such type, so its H.264 encoder does not start and every client gets RemoteFX. It is a known problem
([issue 384](https://gitlab.gnome.org/GNOME/gnome-remote-desktop/-/work_items/384)) with a proposed fix
([merge request 454](https://gitlab.gnome.org/GNOME/gnome-remote-desktop/-/merge_requests/454)), neither of them ours.

## The pointer

GNOME Remote Desktop draws the pointer into the video of an extended screen, so it moves at the pace of the frames. With a local
modification that sends it apart, it was still not smooth: 130-300 KB of data were always waiting unread in the laptop, 1-3
seconds of delay. The computer decides how many frames to keep on the way from the time an answer takes, and our answer waited
behind the frames, so the queue kept itself full.

| | Before | Reading ahead | Own network thread |
|---|---|---|---|
| Unread data | 130-300 KB | 0-3 KB | 0 |
| Pointer moves shown per second | about 28 | 29-48 | 50-57 |
| From arrival to the screen, median | about 850 ms (estimated by correlation) | 10 ms | 5 ms |
| The same, slowest 1% | not measured | 80 ms | 21 ms |

With a very heavy video (up to 2.8 MB/s) the queue in the client had to grow from 4 to 16 MB: with 4 MB, reading stopped for up to
4 seconds. The wifi fills up too in that case, and the client can do nothing about it.

## With OpenDisplay

On 23 December 2026 the same laptop was used over wifi with OpenDisplay and a full-screen YouTube video:

- 25-50 frames per second sent; about 3900 frames without asking for a new key frame;
- the service on the computer used 45 seconds of processor in 18 minutes, and at most 104 MB;
- the author judged the pointer perfect and the picture much better than before.

These are not directly comparable with the tables above. In a virtual machine without a hardware pointer, moving the mouse lowers the
video from 60 to about 24 frames per second, because every move is a new picture to show.

### On a slow network

Measured on 26 December 2026 in containers on the computer, with a network slowed down by the kernel and a film that needs about
10 Mbit/s (1280x800, 30 frames per second). The delay goes from the capture to the arrival of the whole frame: decoding and
drawing are not in it.

| Network | Before: frames per second | Before: delay, median / slowest 5% | Now: frames per second | Now: delay, median / slowest 5% |
|---|---|---|---|---|
| 12 Mbit/s | 30 | 34 / 37 ms | 30 | 38 / 49 ms |
| 6 Mbit/s | 17 | 1439 / 1599 ms | 30 | 37 / 112 ms |

Frames waited in the socket and in the service. Now little can wait there, and the picture gets less detailed when the network does not
keep up, then slowly better again. When the network slows down suddenly, the delay reaches about 0.6 seconds for a moment.

### CPU or graphics card

8 seconds of the same film, at the same size (10 Mbit/s), on an Intel Arrow Lake with FFmpeg:

| | x264 (CPU) | VA-API (graphics card) |
|---|---|---|
| Processor time | 1.89 s | 0.37 s |
| Likeness to the original (SSIM) | 0.895 | 0.897 |
| Time for one frame in the service, median | 2.2 ms | 3.5 ms |

On a slow network VA-API is more cautious: a change of quality costs it a key frame.

## Not measured

- The laptop's own CPU with OpenDisplay, alone and with the webcam on.
- The delay from the computer's screen to the laptop's.
- The time from power-on to the picture with the new client (51.5 s with FreeRDP, version 0.1.0).
- Sessions of more than an hour, and any other laptop.
