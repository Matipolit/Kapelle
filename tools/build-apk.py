#!/usr/bin/env python3
"""Build signed release APKs of the Android app (`android/`): the phone's, and the watch's.

The APK is signed with Kapelle's release key, which lives outside the
repository: `~/.local/share/kapelle/android-release.jks`, its password beside
it in `android-release.json` (both readable by you alone). The first run
makes them. Keep a copy: an APK signed with another key won't install over
one signed with this one (the app has to be uninstalled first, losing its
key and its paired hosts). The watch app is signed with it too: the Wearable
Data Layer joins only the apps of one name signed with one key.

The phone's has Kapelle's Rust in it (`crates/android`), which Gradle builds with the NDK for
64-bit phones: `sdkmanager --install "ndk;29.0.14206865"` and `rustup target add
aarch64-linux-android`, once.

The version is Kapelle's, with the build's time and commit, as the desktop
packages have it; the version code is the build's time in minutes, so each
build installs over the one before.

    tools/build-apk.py            # the APKs, in target/android/ (kapelle-wear-… for the watch)
    tools/build-apk.py --test     # and the JVM tests first
    tools/build-apk.py --install  # and installed on every phone and watch adb reaches

`--install` connects first to the devices that offer wireless debugging on this
network (a watch or phone paired with `adb pair` once), then installs the
watch's APK on each watch and the phone's on each other device, over what is
there. An install that fails is told, never answered by uninstalling: that
would lose the app's key and its paired hosts.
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


def adb_path(sdk):
    """The SDK's adb, else the one on PATH."""
    bundled = sdk / "platform-tools/adb"
    if bundled.exists():
        return str(bundled)
    found = shutil.which("adb")
    if not found:
        sys.exit(f"error: no adb in {sdk / 'platform-tools'} or on PATH; install platform-tools with sdkmanager")
    return found


def adb(path, *args):
    """What adb says to `args`, or None when it fails."""
    done = subprocess.run([path, *args], capture_output=True, text=True, timeout=60)
    return done.stdout if done.returncode == 0 else None


def devices(path):
    """The devices adb can use, each with whether it is a watch, after connecting to those that
    offer wireless debugging here. Those it can't use yet are told, with what to do."""
    # A device paired once, its wireless debugging on, is found by mDNS: its port changes each time.
    for line in (adb(path, "mdns", "services") or "").splitlines():
        fields = line.split()
        if len(fields) >= 3 and fields[1].startswith("_adb-tls-connect."):
            adb(path, "connect", fields[2])
    found = []
    for line in (adb(path, "devices") or "").splitlines()[1:]:
        fields = line.split()
        if len(fields) < 2:
            continue
        serial, state = fields[0], fields[1]
        if state != "device":
            why = "allow USB debugging on it" if state == "unauthorized" else f"it is {state}"
            print(f"skipped {serial}: {why}", file=sys.stderr)
            continue
        characteristics = adb(path, "-s", serial, "shell", "getprop", "ro.build.characteristics") or ""
        found.append((serial, "watch" in characteristics.strip().split(",")))
    return found


def install(path, phone_apk, watch_apk):
    """Installs each APK on the devices it is for; False if any install failed or none was made."""
    reached = devices(path)
    if not reached:
        print("error: adb reaches no phone or watch. Plug the phone in with USB debugging on, or turn on "
              "wireless debugging (on a watch, once: adb pair <address> <code>); see android/README.md",
              file=sys.stderr)
        return False
    ok = True
    for serial, watch in reached:
        apk = watch_apk if watch else phone_apk
        done = subprocess.run([path, "-s", serial, "install", "-r", str(apk)], capture_output=True, text=True)
        said = (done.stdout + done.stderr).strip().splitlines()
        if done.returncode == 0:
            print(f"installed {apk.name} on {serial} ({'watch' if watch else 'phone'})")
            continue
        ok = False
        reason = next((line for line in said if "Failure" in line or "INSTALL_" in line), said[-1] if said else "no reason given")
        if "UPDATE_INCOMPATIBLE" in reason:
            reason += " (the installed app is signed with another key, a debug build's perhaps)"
        print(f"error: couldn't install {apk.name} on {serial}: {reason}", file=sys.stderr)
    return ok


def main():
    parser = argparse.ArgumentParser(description="Build a signed release APK of the Android app.")
    parser.add_argument("--test", action="store_true", help="run the JVM tests first")
    parser.add_argument("--install", action="store_true", help="install the APKs on every phone and watch adb reaches")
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
    apks = []
    for module, name in (("app", "kapelle"), ("wear", "kapelle-wear")):
        built = ANDROID / f"{module}/build/outputs/apk/release/{module}-release.apk"
        # The flag quiets the JDK's warning about the native library apksigner loads.
        subprocess.run([str(apksigner(sdk)), "-J-enable-native-access=ALL-UNNAMED", "verify", str(built)], check=True)
        destination = target / f"{name}-{version}.apk"
        shutil.copyfile(built, destination)
        print(destination)
        apks.append(destination)

    if args.install and not install(adb_path(sdk), *apks):
        sys.exit(1)


if __name__ == "__main__":
    main()
