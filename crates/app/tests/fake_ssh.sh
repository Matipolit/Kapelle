#!/bin/sh
# A stand-in for ssh in tests: skips ssh's options, takes the destination, and runs the rest
# of the command line here, with `kapelle` meaning $KAPELLE_BIN.
while [ $# -gt 0 ]; do
    case "$1" in
        -T) shift ;;
        -o) shift 2 ;;
        *) break ;;
    esac
done
shift # the destination
if [ "$1" = kapelle ]; then
    shift
    exec "$KAPELLE_BIN" "$@"
fi
exec "$@"
