#!/usr/bin/env sh
#
# name: Suspend
# icon: system-suspend
# description: Suspend the system
# keywords: suspend sleep

set -eu

busctl call --system org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager SuspendThenHibernate b false ||
    busctl call --system org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager Suspend b false
