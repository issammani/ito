#!/usr/bin/env bash

set -euo pipefail

if [[ ! -e /dev/loop-control ]]; then
    mknod /dev/loop-control c 10 237
fi

for device in /sys/block/loop*; do
    [[ -e "$device/dev" ]] || continue

    name="${device##*/}"

    IFS=: read -r major minor < "$device/dev"

    if [[ ! -e "/dev/$name" ]]; then
        mknod "/dev/$name" b "$major" "$minor"
    fi
done

exec "$@"