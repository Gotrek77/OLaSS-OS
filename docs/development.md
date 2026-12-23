**English** · [Italiano](development.it.md)

# Development

How to build, test and measure OLaSS-OS, and how its documents are kept. The parts are described in
[Architecture](architecture.md).

## Building

```sh
./build-freerdp.sh   # packages: FreeRDP and olass-client → build/repo/
./build-stick.sh     # image → build/olass-os.img, and build/SOURCES.txt
```

- `build-freerdp.sh` must run again after a change in `client/`. It refuses uncommitted changes in `client/`, `VERSION`,
  `LICENSE` or `stick/olass-client/`, so that the package always matches a commit.
- The package is built without network, from the crates that `Cargo.lock` names, and runs the Rust tests while building.
- The pictures come from `client/art/status.svg`. After changing it run `client/art/render.sh`, which needs `rsvg-convert`
  and ImageMagick, and commit the results.

## Tests

| What | Command | Needs |
|---|---|---|
| Shell scripts and documents | `sh tests/run.sh` | nothing |
| Rust code | see below | Docker |
| Image against GNOME Remote Desktop | `sh test-vm.sh` | KVM, a GNOME session, `host-setup.sh` done |
| Real laptop | [checklist](hardware-checklist.md) | a laptop |

`client/` links Alpine's libraries, so its tests run in an Alpine container:

```sh
docker build -t olass-dev - <<'END'
FROM alpine:3.25
RUN apk add --no-cache cargo rust rust-clippy git pkgconf libseat-dev linux-headers \
    font-dejavu openh264 libva-dev clang-libclang
END
run() {
    docker run --rm -v "$PWD:/src:ro" -v olass-cargo:/cargo -w /src/client \
        -e CARGO_HOME=/cargo/home -e CARGO_TARGET_DIR=/cargo/target olass-dev cargo "$@"
}
run test --workspace --locked
run clippy --workspace --all-targets --locked -- -D warnings
```

A few tests are ignored by default because they need a real GPU, screen or webcam.

### The image in a virtual machine

`test-vm.sh` stops and restarts GNOME Remote Desktop, so it drops any laptop connected through it.

| Option | What it does |
|---|---|
| `--client freerdp` or `olass` | the client on the stick |
| `--expect-avc` | fails if the computer did not send H.264 (with `--client olass`) |
| `--bad-cert` | wrong fingerprint: the stick must never connect |
| `--keep` | leaves the machine connected until Enter |
| `--measure=SECONDS` | CPU and memory of the client, after the checks |

There is no such script for OpenDisplay: the trials so far were done by hand, with the laptop side in a virtual
machine and the computer side in a container with its own GNOME.

### Looking at a problem on the laptop

The Debug entry of the boot menu gives a root console and, with the key from `write-stick.sh`, SSH. It uses FreeRDP; adding
`sd.olass` to the boot line runs `olass-client` there too. The client logs to `/var/log/messages`.

| Command on the laptop | Use |
|---|---|
| `olass-client run --timing` | decoding and drawing time of every frame (RDP only) |
| `olass-client run --record FILE` | records the graphics of one RDP connection. It holds what was on the screen: keep it private |
| `olass-client replay FILE WIDTH HEIGHT` | plays a recording without a screen, to measure decoding |
| `olass-client test-pattern SECONDS` | coloured bands, to check the screen alone |
| `sd-measure SECONDS NAME...` | average CPU and memory of programs |

## Rules

- FreeRDP stays the default until the author decides otherwise.
- Nothing on this branch is merged into `main`, tagged or released before that decision.
- Never ship a modified GNOME Remote Desktop. A measurement made with one says so.
- Code and comments are in English; messages for the user are in `lang/`, in every language.
- Whatever comes from the network, a device or the stick is checked before use.
- No recordings of real screens or webcams, passwords, addresses or names of machines in the repository.

## Documents

Every document exists in English (`X.md`) and Italian (`X.it.md`). **A change in the code updates both in the same
commit**: options, messages, ports, limits, defaults and what has been tried.

`tests/docs.test.sh`, part of `tests/run.sh`, checks that both files exist and have the same headings, tables, lists and code
blocks, and that links between documents lead somewhere. It cannot tell whether the text is true or well translated: that
is for whoever makes the change.

- Take facts from the code, and measurements from a trial, with its conditions.
- Say what has not been tried.
- The technical reports describe work done at a given time: correct their mistakes, and add new results with a date.
