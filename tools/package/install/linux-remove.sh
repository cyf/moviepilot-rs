#!/bin/sh
set -eu
case "${1:-0}" in
    remove|purge|0) exec /usr/bin/mp-install uninstall ;;
esac
