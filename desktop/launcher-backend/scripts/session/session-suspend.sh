#!/usr/bin/env sh
#
# name: Suspend
# icon: system-suspend
# description: Suspend the system
# keywords: suspend sleep 睡眠 挂起

set -eu

systemctl suspend-then-hibernate || systemctl suspend
