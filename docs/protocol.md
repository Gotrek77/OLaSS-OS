**English** · [Italiano](protocol.it.md)

# Protocol

What travels between a computer and a laptop with `SD_CLIENT=opendisplay`. The code is in `client/secure/`
(pairing, encryption, side channel) and `client/src/od/` (the laptop's side).

The screen itself follows [OpenDisplay](https://github.com/peetzweg/opendisplay)'s own `PROTOCOL.md`, version 3 of the
protocol (`pv=3`), and is not repeated here. Pairing and encryption follow section 11 as proposed in its
[pull request 464](https://github.com/peetzweg/opendisplay/pull/464), at commit `3b133f2`. That is **not part of a
released OpenDisplay**, and may change. The side channel is ours.

## Ports and announcements

The laptop listens; the computer connects. All ports are TCP.

| Port | Announced by mDNS as | Use |
|---|---|---|
| 9000 | `_opensidecar._tcp` with `sec=1` | OpenDisplay without encryption. Announced so that senders list the laptop, **never opened** |
| 9002 | `_od-tls._tcp` | the screen: video, pointer, control |
| 9003 | `_od-pair._tcp` | pairing |
| 9004 | not announced | side channel: webcam and power |

All announcements carry `id=` with the laptop's id; the first also has `pv=`. The name is "OLaSS" and the laptop's
model. The computer finds the side channel two ports after the address of the live screen.

mDNS is not trusted: anybody can announce anything. It only says where to try, and the keys decide.

## Pairing

The two sides prove to each other that they know the same six digits, without sending them, and then exchange their
public keys. Whoever listens or stands in between cannot learn the code, swap a key, or search for the code afterwards.

Each message is a 4-byte big-endian length and that many bytes of JSON, at most 16 KiB.

| # | From | `type` | Fields |
|---|---|---|---|
| 1 | computer | `pairStart` | `pv` (1), `id`, `name`, `A` |
| 2 | laptop | `pairChallenge` | `id`, `name`, `salt`, `B`; the code is on the screen now |
| 3 | computer | `pairProof` | `M1`, `spki`, `mac` |
| 4 | laptop | `pairDone` | `M2`, `spki`, `mac`; the pairing is already saved |
| | laptop | `pairError` | `reason`, and `retryAfter` in seconds if locked |

`reason` is one of `malformed`, `code`, `expired`, `locked`, `identity`, `unavailable`. `A`, `B`, `salt`, `M1` and `M2` are
hexadecimal; `spki` and `mac` are base64.

### Calculations

SRP-6a with the 3072-bit group of RFC 5054 (`g` = 5) and SHA-256 as `H`. `|` joins bytes, and `PAD` fills a
number with zeros on the left to 384 bytes.

```text
I  = "opendisplay-pair"          salt = 16 random bytes, new for each attempt
x  = H(salt | H(I | ":" | code))
v  = g^x
k  = H(PAD(N) | PAD(g))
A  = g^a                         a, b = 256 random bits, new for each attempt
B  = k*v + g^b
u  = H(PAD(A) | PAD(B))
S  = (B - k*g^x)^(a + u*x)       on the computer
S  = (A * v^u)^b                 on the laptop
K  = H(PAD(S))
M1 = H((H(PAD(N)) xor H(PAD(g))) | H(I) | salt | PAD(A) | PAD(B) | K)
M2 = H(PAD(A) | M1 | K)
```

A or B equal to zero modulo N is refused. The arithmetic with secrets takes constant time.

The public keys are vouched for with a key taken from `K`:

```text
key = HKDF-SHA256(ikm = K, salt = "OpenDisplay-Pair-v1", info = "identity", 32 bytes)
mac = HMAC-SHA256(key, F(role) | F(id) | F(spki))     F(x) = 4-byte length of x | x
```

`role` is `sender` for the computer and `receiver` for the laptop, so a message cannot be sent back to its author.

### Limits

| Rule | Value |
|---|---|
| A code is valid for | one attempt, 120 seconds |
| Answer after a wrong code | after 1 second |
| Lock | after 5 wrong codes within 60 minutes |
| Length of the lock | 5, 10, 20, 40, then 60 minutes; back to 5 after a successful pairing or a restart |
| Tries this leaves in a day | about 130, out of a million codes |
| While a computer uses the laptop | pairing is refused (`unavailable`) |
| Same id, different key | refused |

## Encryption

Mutual TLS 1.3 on ports 9002 and 9004. The laptop is the server.

- Each side has one P-256 key in a self-signed certificate. The certificate is only a container: authorities,
  names and dates are not looked at.
- Each side accepts only public keys it got from a pairing, compared byte for byte (`SubjectPublicKeyInfo`). The
  computer accepts only the key of the laptop it means to reach.
- Sessions are never resumed and the server name is not sent. Resuming would skip the check, and a forgotten
  computer could come back.
- TLS 1.2 is not offered. There is no fallback to an unencrypted connection: that code is only in test builds
  (`plain-listener`), and a test checks that the package is built without it.

A connection has 5 seconds to prove itself, and at most 4 can be waiting. While a computer uses the screen, others are
refused; the same computer connecting again replaces its own old connection.

## Side channel

OpenDisplay has no message for a webcam or for turning the receiver off, so these have a connection of their own.
It works only for the computer whose screen is live, and closes when the screen does. There may be up to 4
connections, and one of them at a time can have the webcam on.

A message is one byte of kind, four bytes of length (big endian) and the body.

| Direction | Kind | Name | Body |
|---|---|---|---|
| laptop → computer | 1 | `CAMERA` | JSON: `name`, `width`, `height`, `fps`. Sent once, if there is a webcam |
| laptop → computer | 2 | `PICTURE` | one H.264 picture (Annex B) |
| laptop → computer | 3 | `GOING` | empty: the laptop is about to turn off or restart |
| computer → laptop | 1 | `CAMERA_ON` | empty: a program uses the webcam |
| computer → laptop | 2 | `CAMERA_OFF` | empty |
| computer → laptop | 3 | `POWER_OFF` | empty |
| computer → laptop | 4 | `RESTART` | empty |

- Unknown kinds are skipped, so either side may be newer.
- The body is at most 1 KiB towards the laptop and 1 MiB towards the computer. A longer one closes the connection.
- The first picture after `CAMERA_ON` is a key frame. On a slow network pictures are left out **before** encoding, so
  every picture that arrives can be decoded.
- The computer accepts a webcam with even sides from 16 to 1920 and 1 to 60 frames per second. The laptop offers at most
  640x480 at 30.
