#!/bin/sh
# Runs the QML unit tests (crates/app/tests/qml/tst_*.qml) with Qt's test
# runner. They need a window, so they run on the desktop by default; set
# QT_QPA_PLATFORM=offscreen to run them without one. The modules the app
# registers in C++ come from tests/qml/imports, stood in for.
root=$(cd "$(dirname "$0")/.." && pwd)
runner=$(qtpaths6 --query QT_HOST_BINS 2>/dev/null)/qmltestrunner
[ -x "$runner" ] || runner=/usr/lib/qt6/bin/qmltestrunner
exec "$runner" -input "$root/crates/app/tests/qml" -import "$root/crates/app/tests/qml/imports" "$@"
