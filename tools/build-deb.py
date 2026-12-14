#!/usr/bin/env python3
"""Build a native Kapelle .deb using the distro's Qt toolchain."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from versioning import package_version


ROOT = Path(__file__).resolve().parents[1]

# These are loaded at run time, so dpkg-shlibdeps cannot infer them from the ELF.
RUNTIME_DEPENDS = (
    "hicolor-icon-theme",
    "qml6-module-org-kde-kirigami",
    "qml6-module-org-kde-kirigamiaddons-delegates",
    "qml6-module-org-kde-kirigamiaddons-formcard",
    "qml6-module-org-kde-notifications",
    "qml6-module-org-kde-syntaxhighlighting",
    "qml6-module-qt-labs-qmlmodels",
    "qml6-module-qtquick",
    "qml6-module-qtquick-controls",
    "qml6-module-qtquick-dialogs",
    "qml6-module-qtquick-layouts",
    "qt6-qpa-plugins",
    "qt6-svg-plugins",
)


def output(command, cwd=ROOT):
    return subprocess.check_output(command, cwd=cwd, text=True).strip()


def main():
    metadata = json.loads(output(["cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"]))
    app = next(package for package in metadata["packages"] if package["name"] == "kapelle")
    # Every build newer than the last, so that installing it upgrades.
    version = f'{package_version(app["version"], ROOT)}-1'
    arch = output(["dpkg", "--print-architecture"])
    qt_qml_version = output(["pkg-config", "--modversion", "Qt6Qml"])
    target = Path(metadata["target_directory"])
    # Named to build.rs, so that a new Qt compiles the QML again.
    cargo_environment = dict(os.environ, KAPELLE_QT_VERSION=qt_qml_version)
    subprocess.run(["cargo", "build", "--release", "--locked", "-p", "kapelle"], cwd=ROOT, env=cargo_environment, check=True)

    os.umask(0o022)
    destination = target / "debian" / f"kapelle_{version}_{arch}.deb"
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=destination.parent) as directory:
        work = Path(directory)
        staging = work / "debian/kapelle"
        files = (
            (target / "release/kapelle", "usr/bin/kapelle", 0o755),
            (ROOT / "data/kapelle.desktop", "usr/share/applications/kapelle.desktop", 0o644),
            (ROOT / "data/kapelle.notifyrc", "usr/share/knotifications6/kapelle.notifyrc", 0o644),
            (ROOT / "crates/app/src/icons/kapelle.svg",
             "usr/share/icons/hicolor/scalable/apps/kapelle.svg", 0o644),
        )
        for source, relative_path, mode in files:
            installed = staging / relative_path
            installed.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, installed)
            installed.chmod(mode)

        control = staging / "DEBIAN/control"
        control.parent.mkdir()

        # dpkg-shlibdeps expects a source control file and a staged binary.
        (work / "debian/control").write_text(f"Source: kapelle\n\nPackage: kapelle\nArchitecture: {arch}\n")
        shlibs = output(["dpkg-shlibdeps", "-O", "-edebian/kapelle/usr/bin/kapelle"], cwd=work)
        linked_depends = shlibs.removeprefix("shlibs:Depends=")
        # The QML cache hook uses private declarative types.
        depends = ", ".join((
            linked_depends,
            f"qt6-declarative-private-abi (= {qt_qml_version})",
            *RUNTIME_DEPENDS,
        ))

        control.write_text(
            f"Package: kapelle\n"
            f"Version: {version}\n"
            f"Architecture: {arch}\n"
            "Section: devel\n"
            "Priority: optional\n"
            "Maintainer: Mateusz Polito <matipolit@gmail.com>\n"
            f"Depends: {depends}\n"
            "Recommends: qt6-wayland\n"
            "Description: Desktop app for working with coding agents\n"
            " Kapelle provides a Qt Quick interface for projects and conversations\n"
            " with locally installed coding agents.\n"
        )
        package = work / destination.name
        subprocess.run(["dpkg-deb", "--root-owner-group", "--build", staging, package], check=True)
        package.replace(destination)
    print(destination)


if __name__ == "__main__":
    main()
