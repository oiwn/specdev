#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
sh scripts/content.sh
# Zola compiles sass/site.scss itself; no other build tools.
case "${1:-build}" in
    build) zola build ;;
    dev) zola serve ;;
    check) zola build; ruby scripts/check.rb ;;
    *) echo 'Usage: sh website/scripts/build.sh [build|dev|check]' >&2; exit 1 ;;
esac
