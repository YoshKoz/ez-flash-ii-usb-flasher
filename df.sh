#!/bin/bash
cd /mnt/c/Development/YoshKoz/ez-flash-ii-usb-flasher || exit 1
for f in "$@"; do
  echo "########## $f ##########"
  if [ -f "$f" ]; then cat "$f"; else echo "(missing)"; fi
  echo
done
