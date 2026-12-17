#!/usr/bin/env python3
"""Build signed release APKs of the Android app (`android/`): the phone's, and the watch's.

The APK is signed with Kapelle's release key, which lives outside the
repository: `~/.local/share/kapelle/android-release.jks`, its password beside
it in `android-release.json` (both readable by you alone). The first run
makes them. Keep a copy: an APK signed with another key won't install over
one signed with this one (the app has to be uninstalled first, losing its
key and its paired hosts). The watch app is signed with it too: the Wearable
Data Layer joins only the apps of one name signed with one key.

The version is Kapelle's, with the build's time and commit, as the desktop
packages have it; the version code is the build's time in minutes, so each
build installs over the one before.

    tools/build-apk.py            # the APKs, in target/android/ (kapelle-wear-… for the watch)
    tools/build-apk.py --test     # and the JVM tests first
"""

import argparse
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import time

from versioning import package_version


ROOT = Path(__file__).resolve().parents[1]
ANDROID = ROOT / "android"
KEY_DIR = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share") / "kapelle"
KEYSTORE = KEY_DIR / "android-release.jks"
KEY_INFO = KEY_DIR / "android-release.json"
ALIAS = "kapelle"


def sdk_dir():
    """The Android SDK: the one `local.properties` names, else `ANDROID_HOME`, else `~/Android/Sdk`."""
    properties = ANDROID / "local.properties"
    if properties.exists():
        for line in properties.read_text().splitlines():
            if line.startswith("sdk.dir="):
                return Path(line.removeprefix("sdk.dir="))
    for name in ("ANDROID_HOME", "ANDROID_SDK_ROOT"):
        if os.environ.get(name):
            return Path(os.environ[name])
    return Path.home() / "Android/Sdk"


def release_key():
    """The keystore and its password, made on the first run."""
    if KEYSTORE.exists() and KEY_INFO.exists():
        return json.loads(KEY_INFO.read_text())["password"]
    if KEYSTORE.exists():
        sys.exit(f"error: {KEYSTORE} is there without {KEY_INFO}, which holds its password; put that back")
    KEY_DIR.mkdir(parents=True, exist_ok=True)
    password = secrets.token_urlsafe(24)
    old_umask = os.umask(0o077)
    try:
        KEY_INFO.write_text(json.dumps({"password": password, "alias": ALIAS}) + "\n")
        subprocess.run(
            ["keytool", "-genkeypair", "-keystore", str(KEYSTORE), "-storetype", "PKCS12", "-alias", ALIAS,
             "-keyalg", "RSA", "-keysize", "4096", "-validity", "10000", "-dname", "CN=Kapelle",
             "-storepass:env", "KAPELLE_STORE_PASSWORD"],
            env=dict(os.environ, KAPELLE_STORE_PASSWORD=password), check=True, capture_output=True)
    except subprocess.CalledProcessError as err:
        KEY_INFO.unlink(missing_ok=True)
        sys.exit(f"error: keytool couldn't make the release key:\n{err.stderr.decode(errors='replace')}")
    finally:
        os.umask(old_umask)
    print(f"Made the release key {KEYSTORE}. Keep a copy of it and of {KEY_INFO}: "
          "updates of the app have to be signed with it.", file=sys.stderr)
    return password


def apksigner(sdk):
    """The newest build tools' apksigner."""
    tools = sorted((sdk / "build-tools").glob("*/apksigner"), key=lambda path: [int(p) if p.isdigit() else 0 for p in path.parent.name.split(".")])
    if not tools:
        sys.exit(f"error: no build tools in {sdk}; install them with sdkmanager")
    return tools[-1]


def main():
    parser = argparse.ArgumentParser(description="Build a signed release APK of the Android app.")
    parser.add_argument("--test", action="store_true", help="run the JVM tests first")
    args = parser.parse_args()

    sdk = sdk_dir()
    if not (sdk / "platforms").is_dir():
        sys.exit(f"error: no Android SDK at {sdk}; give its folder in android/local.properties (sdk.dir=…) or ANDROID_HOME")
    properties = ANDROID / "local.properties"
    if not properties.exists():
        properties.write_text(f"sdk.dir={sdk}\n")

    metadata = json.loads(subprocess.check_output(["cargo", "metadata", "--no-deps", "--format-version", "1"], cwd=ROOT, text=True))
    kapelle = next(package for package in metadata["packages"] if package["name"] == "kapelle")
    version = package_version(kapelle["version"], ROOT)
    code = int(time.time()) // 60

    password = release_key()
    # As Gradle properties in the environment, so the password isn't on a command line.
    environment = dict(
        os.environ,
        ORG_GRADLE_PROJECT_kapelleStoreFile=str(KEYSTORE),
        ORG_GRADLE_PROJECT_kapelleStorePassword=password,
        ORG_GRADLE_PROJECT_kapelleKeyAlias=ALIAS,
        ORG_GRADLE_PROJECT_kapelleVersionName=version,
        ORG_GRADLE_PROJECT_kapelleVersionCode=str(code),
    )
    tasks = (["testReleaseUnitTest"] if args.test else []) + ["assembleRelease"]
    subprocess.run(["./gradlew", "--quiet", *tasks], cwd=ANDROID, env=environment, check=True)

    target = Path(metadata["target_directory"]) / "android"
    target.mkdir(parents=True, exist_ok=True)
    for module, name in (("app", "kapelle"), ("wear", "kapelle-wear")):
        built = ANDROID / f"{module}/build/outputs/apk/release/{module}-release.apk"
        # The flag quiets the JDK's warning about the native library apksigner loads.
        subprocess.run([str(apksigner(sdk)), "-J-enable-native-access=ALL-UNNAMED", "verify", str(built)], check=True)
        destination = target / f"{name}-{version}.apk"
        shutil.copyfile(built, destination)
        print(destination)


if __name__ == "__main__":
    main()
