#!/usr/bin/env python3
"""Build a native Kapelle package for Arch Linux using the system's Qt.

Like tools/build-deb.py: cargo builds the program, then makepkg packs it
with its desktop entry and icon. Run it on the Arch machine the package is
for; it prints the package's path. Install with `sudo pacman -U <path>`.
"""

import json
import os
from pathlib import Path
import subprocess
import tempfile

from versioning import package_version


ROOT = Path(__file__).resolve().parents[1]

# What the program links against or loads at run time (QML modules and Qt
# plugins aren't visible in the ELF, so they are listed by hand).
DEPENDS = (
    "gcc-libs",
    "glibc",
    "hicolor-icon-theme",
    "kirigami",
    "kirigami-addons",
    "knotifications",
    "qt6-base",
    "qt6-svg",
    "syntax-highlighting",
)
OPTDEPENDS = (
    "qt6-wayland: the native Wayland window",
    "claude-code: the agent Kapelle runs",
)

PKGBUILD = """\
pkgname=kapelle
pkgver={pkgver}
pkgrel=1
pkgdesc='Desktop app for working with coding agents'
arch=('{arch}')
license=('LicenseRef-Proprietary')
depends=({depends})
optdepends=({optdepends})
options=('!debug' '!strip')

package() {{
    install -Dm755 "$KAPELLE_BINARY" "$pkgdir/usr/bin/kapelle"
    install -Dm644 "$KAPELLE_ROOT/data/kapelle.desktop" "$pkgdir/usr/share/applications/kapelle.desktop"
    install -Dm644 "$KAPELLE_ROOT/data/kapelle.notifyrc" "$pkgdir/usr/share/knotifications6/kapelle.notifyrc"
    install -Dm644 "$KAPELLE_ROOT/crates/app/src/icons/kapelle.svg" "$pkgdir/usr/share/icons/hicolor/scalable/apps/kapelle.svg"
}}
"""


def output(command, cwd=ROOT):
    return subprocess.check_output(command, cwd=cwd, text=True).strip()


def quoted(items):
    return " ".join(f"'{item}'" for item in items)


def main():
    metadata = json.loads(output(["cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"]))
    app = next(package for package in metadata["packages"] if package["name"] == "kapelle")
    arch = output(["uname", "-m"])
    # Every build newer than the last, so that installing it upgrades.
    pkgver = package_version(app["version"], ROOT)
    # The QML cache hook uses private declarative types: the package is for
    # exactly the Qt Declarative it was built against.
    qt_qml_version = output(["pkg-config", "--modversion", "Qt6Qml"])
    target = Path(metadata["target_directory"])
    # Named to build.rs, so that a new Qt compiles the QML again.
    cargo_environment = dict(os.environ, KAPELLE_QT_VERSION=qt_qml_version)
    subprocess.run(["cargo", "build", "--release", "--locked", "-p", "kapelle"], cwd=ROOT, env=cargo_environment, check=True)

    os.umask(0o022)
    destination = target / "arch"
    destination.mkdir(parents=True, exist_ok=True)
    depends = (*DEPENDS, f"qt6-declarative={qt_qml_version}")
    with tempfile.TemporaryDirectory(dir=destination) as directory:
        work = Path(directory)
        (work / "PKGBUILD").write_text(PKGBUILD.format(
            pkgver=pkgver,
            arch=arch,
            depends=quoted(depends),
            optdepends=quoted(OPTDEPENDS),
        ))
        environment = dict(
            os.environ,
            KAPELLE_BINARY=str(target / "release/kapelle"),
            KAPELLE_ROOT=str(ROOT),
            PKGDEST=str(destination),
        )
        # --nodeps: the dependencies are what the built program needs, already
        # checked by building it; makepkg needn't ask pacman again.
        subprocess.run(["makepkg", "--force", "--nodeps", "--noconfirm"], cwd=work, env=environment, check=True)
    packages = sorted(destination.glob(f"kapelle-{pkgver}-1-{arch}.pkg.tar.*"), key=lambda path: path.stat().st_mtime)
    if not packages:
        raise SystemExit(f"makepkg made no package in {destination}")
    print(packages[-1])


if __name__ == "__main__":
    main()
