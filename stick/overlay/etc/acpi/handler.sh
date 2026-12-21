#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# OLaSS-OS ACPI handler (replaces the acpid default, which puts laptops to sleep):
# the power button powers off; lid, sleep button and AC events do nothing.
# <dev-class>:<dev-name>:<notif-value>:<sup-value>
case "$1" in
    button/power*) poweroff ;;
esac
exit 0
