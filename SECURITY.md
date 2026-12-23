# Security policy

*[Italiano](SECURITY.it.md)*

## Reporting a vulnerability

Please **do not open a public issue** for a security problem. Report it privately instead:
on GitHub, open the **Security** tab of this repository and choose **Report a vulnerability**.
Only you and the maintainer can see the report.

Include what you can: the OLaSS-OS version (`VERSION`, or the status screen of a stick with FreeRDP; for the branch, the commit), what you did,
what happened, and how someone could take advantage of it.

OLaSS-OS is maintained by one person in their free time. Expect a first answer within a week or two;
once a fix is out, the report becomes a public advisory, crediting you if you wish.

## What is in scope

- The stick: its system, `sd-client`, `sd-identity`, `sd-power`, the network manager, the boot entries.
- `olass-client` (`client/`): what it does with data from the network, from the computer and from a webcam.
- Pairing and encryption (`client/secure/`), described in [Protocol](docs/protocol.md).
- The host side: `host/host-setup.sh` (certificate, password, firewall rules) and `write-stick.sh`.
- The build: `build-freerdp.sh`, `build-stick.sh`, and what they put in the image.

Problems in GNOME Remote Desktop, FreeRDP, OpenDisplay or Alpine Linux themselves belong to those projects; tell us
anyway if OLaSS-OS makes them worse. The README lists the risks already known and accepted
("Residual risks"); a way to make one of them worse is welcome. What has been reviewed so far, and what
has not, is in the [security report](docs/reports/security.md).

## Supported versions

Only the latest release gets fixes. Version 2.0 is in development and not released: reports about its
branch are welcome too.
