**English** · [Italiano](security.it.md)

# Technical report: security

December 2026. What has been examined, what was found, and what nobody has looked at yet. Known and accepted risks are in the
[README](../../README.md#residual-risks-accepted); how to report a problem is in [SECURITY](../../SECURITY.md).

All of this was done by the author with the help of AI tools. **No outside expert has audited the project.**

## What is protected, and from whom

| Who | What they must not manage to do | What stops them |
|---|---|---|
| Somebody on the same network | see the screen, use the webcam, turn the laptop off | encryption, and keys fixed at pairing |
| Somebody pretending to be the laptop | receive the picture | the computer accepts only the known key |
| Somebody pretending to be the computer | take over the laptop's screen, or get the RDP password | known key (OpenDisplay), fixed certificate (RDP) |
| Somebody with a lost stick | click on the computer | the laptop's input is refused, unless "Its mouse" was turned on |
| Somebody guessing codes | pair | waits up to an hour: about 130 tries a day out of a million |
| A paired computer | fill the laptop's memory, run programs on it | limits on every message; two power commands and nothing else |

**Not protected:** whoever holds the stick or the laptop. The stick's files can be read, and the Debug entry gives a root console.

## Versions 0.1.x (17-18 December 2026)

A review of the code, then a penetration test on version 0.1.0 with the real laptop. Nothing was scanned beyond the stick and the computer.

What held:

- normal boot: no TCP port open out of 65535, over IPv4 and IPv6;
- Debug boot: SSH accepts only the configured key, never a password;
- the display user cannot become root, and the keyboard cannot leave the screen program;
- the computer refuses wrong credentials and old versions of TLS, and the firewall blocks networks that are not allowed.

What was found:

| Finding | What was done |
|---|---|
| "View only" of GNOME Remote Desktop does not cover the clipboard | documented; fix proposed ([merge request 483](https://gitlab.gnome.org/GNOME/gnome-remote-desktop/-/merge_requests/483)) |
| One forged answer on the network could stop the stick until a restart | it tries again every 60 s |
| SSH was announced even when closed | announced only on the Debug boot |
| Root had an empty password, though no login reached it | password locked |
| The RDP password was visible in the list of processes | passed through standard input |
| The Alpine ISO was checked only against its own site | its signature is checked |

## Version 2.0: pairing, encryption, side channel (23 December 2026)

Reviews made by AI agents that had not written the code: one for pairing and encryption, two rounds for the webcam and power channel. No
problem of high severity. These were found and fixed:

| Finding | Fix |
|---|---|
| Codes could be guessed at a steady pace all day | the wait grows, up to an hour |
| A false laptop could make the computer give up reconnecting | it tries again after 60 s |
| Names from the network could hold control characters | removed |
| A paired computer could fill the laptop's memory | a limit on what waits to be handled |
| During pairing, a computer could claim another one's id | refused if the key is different |
| Root read a file that the display user could replace with something else | time and size limits, and only two words known |
| The power command could be read half written | written in one step |

Pairing and encryption were also tested against the Swift code of the proposal they follow, in both directions, and with wrong codes, expired
codes, exchanged keys, unknown computers and unencrypted connections. The final image was tried in a virtual machine: wrong code refused,
right code accepted, reconnected by itself after a sudden restart.

### A fault found in use

On 23 December 2026 a laptop that was switched off appeared as "pair it again". The computer had looked for it on the network and, not finding
it, had tried another laptop. The encryption refused the wrong one, as it should: no picture went to it. Now an absent laptop is simply absent.

## Not examined

- The growing wait after wrong codes, the window on the computer and the new attempt after 60 s: written after the review of pairing.
- The later fixes to the webcam's clock and to the choice of the address.
- OpenDisplay's own code, and the libraries used.
- The proposal itself (pull request 464), which its project has not reviewed yet.
- The laptop with version 2.0 has not had a penetration test on real hardware.
