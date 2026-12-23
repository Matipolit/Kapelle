#!/usr/bin/env python3
"""Build a native Kapelle .deb."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

import release
from versioning import package_version


ROOT = Path(__file__).resolve().parents[1]

# These are loaded at run time, so dpkg-shlibdeps cannot infer them from the ELF.
RUNTIME_DEPENDS = (
    "hicolor-icon-theme",
    # Plasma's current activity, for the profiles that follow it (`gdbus`).
    "libglib2.0-bin",
    "libvulkan1",
    "libwayland-client0",
)
# What the window runs when asked: picking files, opening links, showing a program that runs on
# another computer.
RECOMMENDS = (
    "kdialog | zenity",
    "waypipe",
    "xdg-utils",
)


def output(command, cwd=ROOT):
    return subprocess.check_output(command, cwd=cwd, text=True).strip()


def main():
    metadata = json.loads(output(["cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"]))
    app = next(package for package in metadata["packages"] if package["name"] == "kapelle")
    # Every build newer than the last, so that installing it upgrades.
    version = f'{package_version(app["version"], ROOT)}-1'
    arch = output(["dpkg", "--print-architecture"])
    target = Path(metadata["target_directory"])
    release.build(ROOT)

    os.umask(0o022)
    destination = target / "debian" / f"kapelle_{version}_{arch}.deb"
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=destination.parent) as directory:
        work = Path(directory)
        staging = work / "debian/kapelle"
        files = (
            (target / "release/kapelle", "usr/bin/kapelle", 0o755),
            (ROOT / "data/kapelle.desktop", "usr/share/applications/kapelle.desktop", 0o644),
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
        depends = ", ".join((linked_depends, *RUNTIME_DEPENDS))

        control.write_text(
            f"Package: kapelle\n"
            f"Version: {version}\n"
            f"Architecture: {arch}\n"
            "Section: devel\n"
            "Priority: optional\n"
            "Maintainer: Mateusz Polito <matipolit@gmail.com>\n"
            f"Depends: {depends}\n"
            f"Recommends: {', '.join(RECOMMENDS)}\n"
            "Description: Desktop app for working with coding agents\n"
            " Kapelle is a window for projects and conversations\n"
            " with locally installed coding agents.\n"
        )
        if release.V3:
            # Refuses the package on a processor the program can't run on.
            preinst = staging / "DEBIAN/preinst"
            preinst.write_text(f"#!/bin/sh\nset -e\n{release.CPU_CHECK}kapelle_cpu_check\n")
            preinst.chmod(0o755)
        package = work / destination.name
        subprocess.run(["dpkg-deb", "--root-owner-group", "--build", staging, package], check=True)
        package.replace(destination)
    print(destination)


if __name__ == "__main__":
    main()
