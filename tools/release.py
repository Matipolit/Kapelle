"""The release build that goes into a package, and the processor it needs.

On x86-64 it is compiled for x86-64-v3 (AVX2, BMI, FMA: Intel Core since
2013, AMD since 2015): the window's work takes 4 to 6% less time
(`PERF_LEDGER.md`, "Compiler flags"). Only the packages are: `cargo build`,
and with it the relay for a server, runs on any x86-64.

On an older processor the program would only die of an illegal instruction,
so a package looks at the processor as it is installed (`CPU_CHECK`). The
program can't look itself: compiled for v3, it takes AVX2 for granted.

>>> import subprocess, tempfile
>>> def check(flags):
...     with tempfile.NamedTemporaryFile("w", suffix="cpuinfo") as cpuinfo:
...         cpuinfo.write(f"processor\\t: 0\\nflags\\t\\t: {flags}\\n")
...         cpuinfo.flush()
...         script = CPU_CHECK.replace("/proc/cpuinfo", cpuinfo.name) + "kapelle_cpu_check"
...         done = subprocess.run(["sh", "-c", script], capture_output=True, text=True)
...     return done.returncode, done.stderr.strip().splitlines()[-1:]
>>> check("fpu sse4_2 movbe avx f16c abm bmi1 avx2 bmi2 fma")
(0, [])
>>> check("fpu sse4_2 movbe avx f16c abm bmi1 avx_vnni fma")
(1, ['This one lacks: avx2 bmi2'])
"""

import os
import platform
import subprocess

V3 = platform.machine() == "x86_64"

# A shell function for a package's install script. Where the processor can't
# be read (no /proc, as in some chroots) it lets the package in.
CPU_CHECK = """\
kapelle_cpu_check() {
    [ -r /proc/cpuinfo ] || return 0
    lacks=
    for flag in abm avx avx2 bmi1 bmi2 f16c fma movbe; do
        grep -qw "$flag" /proc/cpuinfo || lacks="$lacks $flag"
    done
    [ -z "$lacks" ] && return 0
    echo "This package of Kapelle needs an x86-64-v3 processor (AVX2: Intel Core since 2013, AMD since 2015)." >&2
    echo "Built from its source with 'cargo build --release -p kapelle', Kapelle runs on older ones." >&2
    echo "This one lacks:$lacks" >&2
    return 1
}
"""


def build(root):
    """Compiles Kapelle for a package: `target/release/kapelle`."""
    environment = dict(os.environ)
    if V3:
        environment["RUSTFLAGS"] = f'{environment.get("RUSTFLAGS", "")} -C target-cpu=x86-64-v3'.strip()
    subprocess.run(["cargo", "build", "--release", "--locked", "-p", "kapelle"], cwd=root, env=environment, check=True)


if __name__ == "__main__":
    import doctest

    raise SystemExit(doctest.testmod().failed)
