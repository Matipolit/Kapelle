#!/usr/bin/env python3
"""Build a native Kapelle package for Arch Linux.

Like tools/build-deb.py: cargo builds the program, then makepkg packs it
with its desktop entry and icon. Run it on the Arch machine the package is
for; it prints the package's path. Install with `sudo pacman -U <path>`.
"""

import json
import os
from pathlib import Path
import subprocess
import tempfile

import release
from versioning import package_version


ROOT = Path(__file__).resolve().parents[1]

# What the program links against or loads at run time (the Vulkan loader, the
# Wayland client library and `gdbus` aren't visible in the ELF, so they are
# listed by hand).
DEPENDS = (
    "fontconfig",
    "gcc-libs",
    "glib2",
    "glibc",
    "hicolor-icon-theme",
    "libxkbcommon",
    "vulkan-icd-loader",
    "wayland",
)
OPTDEPENDS = (
    "claude-code: the agent Kapelle runs",
    "kdialog: picking files and folders",
    "waypipe: showing programs that run on another computer",
    "xdg-utils: opening links",
    "zenity: picking files and folders, without kdialog",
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
{install}
package() {{
    install -Dm755 "$KAPELLE_BINARY" "$pkgdir/usr/bin/kapelle"
    install -Dm644 "$KAPELLE_ROOT/data/kapelle.desktop" "$pkgdir/usr/share/applications/kapelle.desktop"
    install -Dm644 "$KAPELLE_ROOT/crates/app/src/icons/kapelle.svg" "$pkgdir/usr/share/icons/hicolor/scalable/apps/kapelle.svg"
}}
"""

# Says so on a processor the program can't run on. It can only warn: pacman
# installs a package whatever its `pre_install` returns.
INSTALL = f"""\
{release.CPU_CHECK}
pre_install() {{
    kapelle_cpu_check
}}

pre_upgrade() {{
    kapelle_cpu_check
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
    target = Path(metadata["target_directory"])
    release.build(ROOT)

    os.umask(0o022)
    destination = target / "arch"
    destination.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=destination) as directory:
        work = Path(directory)
        (work / "PKGBUILD").write_text(PKGBUILD.format(
            pkgver=pkgver,
            arch=arch,
            depends=quoted(DEPENDS),
            optdepends=quoted(OPTDEPENDS),
            install="install=kapelle.install\n" if release.V3 else "",
        ))
        if release.V3:
            (work / "kapelle.install").write_text(INSTALL)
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
