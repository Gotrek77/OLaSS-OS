**English** · [Italiano](webcam.it.md)

# Technical report: the laptop's webcam

December 2026, development branch of version 2.0. How the old laptop's webcam becomes a camera of the computer, and a fault
that the tests did not show.

## Two ways

| | GNOME Remote Desktop | OpenDisplay |
|---|---|---|
| Channel | RDP's own webcam channel (MS-RDPECAM) | our side channel ([protocol](../protocol.md#side-channel)) |
| Who decodes | GNOME Remote Desktop | `od-sender`, with OpenH264 |
| On the computer | PipeWire camera | PipeWire camera, one for each laptop |
| On by default | yes | no: "Its webcam" in the window |

The laptop's part is the same: it reads the webcam (V4L2, YUYV only, at most 640x480 and 30 frames per second), and encodes in H.264 with
OpenH264. A webcam that only gives MJPEG is not offered.

## Choices

- **On only when used.** The webcam and its light turn on when a program on the computer opens the camera, and off when it closes it.
- **Late pictures are left out before encoding.** Every H.264 picture needs the ones before it, so none can be lost once encoded.
- **What the webcam says is not trusted.** A USB device writes its own name and sizes: they are checked before use, and a buffer may be 8 MB
  at most.
- **A connection of its own.** OpenDisplay carries only small text messages from the screen to the computer, so video does not fit there.

## Measurements over RDP

HP Pavilion dv6700, webcam at 640x480 and 24 frames per second, H.264 screen with the author's modified GNOME Remote Desktop (not
distributed), 23 December 2026. CPU of `olass-client`, as a percentage of one core out of two.

| | CPU | Memory |
|---|---|---|
| Full-screen video, webcam off | 36% | 112 MB |
| Full-screen video, webcam on | 78% | 125 MB |
| Idle desktop, webcam on | 28% | 125 MB |

With OpenDisplay the CPU has not been measured yet.

## The picture that stood still

On 23 December 2026, with the first real webcam over OpenDisplay, GNOME's Camera showed one picture and then nothing more. The laptop was
sending and the computer was decoding.

**Cause.** In PipeWire the node that sets the pace must also keep the clock of the whole graph, and each picture must carry its time. Ours did
neither. A program that shows each picture at its time waited for a moment that never came.

**Why the tests had missed it.** The test program took pictures as they arrived, without looking at the clock. Real programs do look.

**Fix.** The node now moves the clock forward and writes the time on each picture. Reproduced and checked with a synchronised test program
and a simulated webcam:

| | Pictures shown in 7 s | Dropped |
|---|---|---|
| Before | 0 | not counted |
| After | 196 | 0 |

**Lesson.** The webcam is now tested with programs that follow the clock, as the real ones do.

The same day it was tried with the real webcam, on the HP Pavilion dv6700 over wifi: GNOME's Camera shows moving video, and stays smooth
together with a full-screen YouTube video and the mouse moving, by the author's eye. Meanwhile the computer sent the screen at 30-59 frames
per second, never had to send a new key frame, and its sender used 27% of a core.

GNOME's Camera stops the webcam by itself when its window is no longer visible, and starts it again when it is: the light follows.

## Limits

- Programs that read only `/dev/video*` do not see the camera.
- No sound.
- With RDP, a webcam plugged in during a session is noticed at the next one.
- Not tried: video calls in a browser over OpenDisplay, and two real webcams at once. Two simulated ones work together.
