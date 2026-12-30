#!/usr/bin/env python3
"""What the Android app costs on a phone: its text work, its start, its frames, its size.

    tools/perf/phone.py [--serial S] [--parts speed,start,frames (or fling, stream, opened, large)] [--apk FILE]

Builds the `bench` build (the release one as `org.kapelle.android.bench`, beside the
Kapelle that is on the phone, which isn't touched), installs it on the one device adb
reaches, and prints a Markdown table. The frames are of the app with the demo host of its
tests, served from this computer: 20 flings through a long thread, and a reply of code
streaming in. `--apk` measures a bench build made before, of another commit, in place of one made now.
The phone must be unlocked, and is left with the bench app closed.
"""
import argparse
import pathlib
import re
import statistics
import subprocess
import sys
import time
import xml.etree.ElementTree as xml

ROOT = pathlib.Path(__file__).resolve().parents[2]
ANDROID = ROOT / "android"
APP = "org.kapelle.android.bench"
MAIN = f"{APP}/org.kapelle.android.MainActivity"
sys.path.insert(0, str(ROOT / "tools"))
build_apk = __import__("build-apk")


class Phone:
    def __init__(self, serial):
        self.adb = build_apk.adb_path(build_apk.sdk_dir())
        if not serial:
            lines = subprocess.check_output([self.adb, "devices"], text=True).splitlines()[1:]
            serials = [line.split()[0] for line in lines if line.endswith("\tdevice")]
            if len(serials) != 1:
                sys.exit(f"error: adb reaches {len(serials)} devices; name one with --serial")
            serial = serials[0]
        self.serial = serial

    def run(self, *args):
        return subprocess.run([self.adb, "-s", self.serial, *args], capture_output=True, text=True, check=True, timeout=180).stdout

    def shell(self, command):
        return self.run("shell", command)

    def nodes(self):
        """What the screen shows, as uiautomator has it."""
        for _ in range(5):
            out = self.shell("uiautomator dump /sdcard/kapelle-bench.xml >/dev/null 2>&1; cat /sdcard/kapelle-bench.xml; rm -f /sdcard/kapelle-bench.xml")
            if out.startswith("<?xml"):
                return list(xml.fromstring(out).iter("node"))
            time.sleep(0.5)
        return []

    def find(self, words, seconds=15):
        """The middle of the first thing on screen whose text, description or class has `words`."""
        end = time.time() + seconds
        while time.time() < end:
            nodes = [(node.get(name, ""), node) for node in self.nodes() for name in ("text", "content-desc", "class")]
            # What says exactly that before what only has it in it.
            for said, node in sorted(nodes, key=lambda pair: pair[0] != words):
                if words in said:
                    left, top, right, bottom = map(int, re.findall(r"\d+", node.get("bounds")))
                    return (left + right) // 2, (top + bottom) // 2
            time.sleep(0.4)
        return None

    def tap(self, words, seconds=15):
        at = self.find(words, seconds)
        if at is None:
            shown = [node.get("text") or node.get("content-desc") for node in self.nodes()]
            sys.exit(f"error: “{words}” isn't on the screen, which shows {[s for s in shown if s][:40]}")
        self.shell(f"input tap {at[0]} {at[1]}")


def speed(phone):
    phone.run("logcat", "-c")
    phone.shell(f"am start -W -n {APP}/org.kapelle.android.SpeedActivity")
    end = time.time() + 120
    while time.time() < end:
        found = re.findall(r"KapelleSpeed: (.+?)\|([\d.]+)\|([\d.]+)", phone.run("logcat", "-d", "-s", "KapelleSpeed"))
        if found and found[-1][0] == "done":
            phone.shell(f"am force-stop {APP}")
            return [(piece, f"{float(median):.0f} µs", f"{float(high):.0f} µs") for piece, median, high in found[:-1]]
        time.sleep(1)
    sys.exit("error: the app never finished its measuring")


def start(phone):
    took = []
    for _ in range(12):
        phone.shell(f"am force-stop {APP}")
        time.sleep(0.8)
        took.append(int(re.search(r"TotalTime: (\d+)", phone.shell(f"am start -W -n {MAIN}")).group(1)))
    took = sorted(took[2:])
    return [("a cold start (10, median and slowest)", f"{statistics.median(took):.0f} ms", f"{took[-1]} ms")]


def frames_of(phone, name):
    said = phone.shell(f"dumpsys gfxinfo {APP}")
    total = int(re.search(r"Total frames rendered: (\d+)", said).group(1))
    slow = int(re.search(r"Janky frames: (\d+)", said).group(1))
    at = {p: re.search(rf"{p}th percentile: (\d+)ms", said).group(1) for p in (50, 95, 99)}
    return (f"{name}: slow frames of {total}", f"{slow} ({100 * slow / max(total, 1):.1f} %)", f"50th {at[50]}, 95th {at[95]}, 99th {at[99]} ms")


def frames(phone, acts=("fling", "stream", "opened", "large")):
    link_file = ANDROID / "app/build/demo-link.txt"
    link_file.unlink(missing_ok=True)
    host = subprocess.Popen(["./gradlew", "--quiet", ":app:testDebugUnitTest", "--tests", "*DemoHost*", "-PkapelleDemo=4", "-PkapelleDemoAddress=127.0.0.1"],
                            cwd=ANDROID, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        end = time.time() + 120
        while not link_file.exists() and time.time() < end:
            time.sleep(0.5)
        link = link_file.read_text().split()[0]
        # Over adb, so that neither the network nor this computer's firewall is in the way.
        port = re.search(r"127\.0\.0\.1(?::|%3A)(\d+)", link).group(1)
        phone.run("reverse", f"tcp:{port}", f"tcp:{port}")
        phone.shell(f"pm clear {APP}")
        phone.shell(f"pm grant {APP} android.permission.POST_NOTIFICATIONS")
        phone.shell(f"am start -W -n {MAIN} -a android.intent.action.VIEW -d '{link}'")
        phone.tap("Pair")
        # Asked once by a new app: to be let off battery optimization.
        if phone.find("Not now", 6):
            phone.tap("Not now")
        rows = []
        for thread, name, act in (("Version 0.7.12", "20 flings through a long thread", fling), ("Why does the sidebar", "a reply of code streaming in", stream),
                                  ("A tool call of each kind", "three calls opened, 20 flings", opened), ("Large replies", "a line of 256 KB and 15,000 values opened", large)):
            if act.__name__ not in acts:
                continue
            open_thread(phone, thread)
            phone.shell(f"dumpsys gfxinfo {APP} reset")
            act(phone)
            rows.append(frames_of(phone, name))
            phone.shell("input keyevent BACK")
            time.sleep(1)
            # That may only have put the keyboard away.
            if phone.find("Back", 0.1):
                phone.tap("Back")
                time.sleep(1)
        return rows
    finally:
        phone.shell(f"am force-stop {APP}")
        phone.run("reverse", "--remove-all")
        host.terminate()
        host.wait()


def open_thread(phone, title):
    if phone.find(title, 8) is None:
        phone.tap("Settled")
    phone.tap(title)
    time.sleep(2)


def size_of(phone):
    return map(int, re.search(r"(\d+)x(\d+)", phone.shell("wm size").splitlines()[-1]).groups())


def fling(phone):
    width, height = size_of(phone)
    for n in range(20):
        low, high = int(height * 0.7), int(height * 0.3)
        a, b = (high, low) if n < 10 else (low, high)
        phone.shell(f"input swipe {width // 2} {a} {width // 2} {b} 120")
        time.sleep(0.6)


def open_calls(phone, titles, wait):
    """Opens calls from the last up: what opens under one pushes it off the screen."""
    width, height = size_of(phone)
    for title in titles:
        for _ in range(30):
            if phone.find(title, 0.1):
                break
            phone.shell(f"input swipe {width // 2} {int(height * 0.35)} {width // 2} {int(height * 0.6)} 200")
        phone.tap(title, 1)
        time.sleep(wait)


def opened(phone):
    open_calls(phone, ("raised bed spacing", "pub fn of_input", "cargo test"), 0.5)
    fling(phone)


def large(phone):
    open_calls(phone, ("many values", "one line"), 3)


def stream(phone):
    phone.tap("android.widget.EditText")
    phone.shell("input text code")
    phone.tap("Send")
    time.sleep(35)


def main():
    parser = argparse.ArgumentParser(description="Measure the Android app on a phone.")
    parser.add_argument("--serial")
    parser.add_argument("--parts", default="speed,start,frames")
    parser.add_argument("--apk", type=pathlib.Path, help="a bench build made before, to measure instead of building one")
    args = parser.parse_args()
    phone = Phone(args.serial)
    emulated = ["-PkapelleBenchX86"] if phone.serial.startswith("emulator") else []
    subprocess.run(["./gradlew", "--quiet", *([] if args.apk else [":app:assembleBench"]), ":app:compileDebugUnitTestKotlin", *emulated], cwd=ANDROID, check=True)
    apk = args.apk or ANDROID / "app/build/outputs/apk/bench/app-bench.apk"
    # Not into a work profile or a Secure Folder.
    phone.run("install", "-r", "--user", "0", str(apk))
    # Asked at the first start otherwise, in front of the app.
    phone.shell(f"pm grant {APP} android.permission.POST_NOTIFICATIONS")
    # Compiled whole, so that what ART learnt by then doesn't change the numbers.
    phone.shell(f"cmd package compile -m speed -f {APP}")
    model, release = (phone.shell(f"getprop {name}").strip() for name in ("ro.product.model", "ro.build.version.release"))
    rows = [("the APK", f"{apk.stat().st_size / 1e6:.2f} MB", "")]
    parts = args.parts.split(",")
    if "speed" in parts:
        rows += speed(phone)
    if "start" in parts:
        rows += start(phone)
    if {"frames", "fling", "stream", "opened", "large"} & set(parts):
        rows += frames(phone, ("fling", "stream", "opened", "large") if "frames" in parts else parts)
    print(f"On a {model}, Android {release}:\n\n| what | median | 95th percentile |\n|---|---|---|")
    for row in rows:
        print("| " + " | ".join(row) + " |")


if __name__ == "__main__":
    main()
