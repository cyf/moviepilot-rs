#!/bin/sh
set -eu

/package/mpc --version
/package/mpd --version
test -f /package/compat/bridge/host.py
