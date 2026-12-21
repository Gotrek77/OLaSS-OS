# Security policy

*[Italiano](SECURITY.it.md)*

## Reporting a vulnerability

Please **do not open a public issue** for a security problem. Report it privately instead:
on GitHub, open the **Security** tab of this repository and choose **Report a vulnerability**.
Only you and the maintainer can see the report.

Include what you can: the OLaSS-OS version (`VERSION`, or the status screen of the stick), what you did,
what happened, and how someone could take advantage of it.

OLaSS-OS is maintained by one person in their free time. Expect a first answer within a week or two;
once a fix is out, the report becomes a public advisory, crediting you if you wish.

## What is in scope

- The stick: its system, `sd-client`, the network manager, the boot entries.
- The host side: `host/host-setup.sh` (certificate, password, firewall rules) and `write-stick.sh`.
- The build: `build-freerdp.sh`, `build-stick.sh`, and what they put in the image.

Problems in GNOME Remote Desktop, FreeRDP or Alpine Linux themselves belong to those projects; tell us
anyway if OLaSS-OS makes them worse. The README lists the risks already known and accepted
("Residual risks"); a way to make one of them worse is welcome.

## Supported versions

Only the latest release gets fixes.
