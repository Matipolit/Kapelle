#!/usr/bin/env python3
"""Reads a process's cost over an interval from /proc: CPU, wakeups (context
switches summed over its threads), memory, threads and GPU memory. Prints one
JSON line. Usage: sample.py <pid> <seconds>"""
import glob, json, os, sys, time

pid, seconds = int(sys.argv[1]), float(sys.argv[2])
tick = os.sysconf("SC_CLK_TCK")


def cpu():
    # utime + stime of the whole process, threads included (fields 14, 15).
    fields = open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()
    return int(fields[11]) + int(fields[12])


def thread_cpu():
    per = {}
    for stat in glob.glob(f"/proc/{pid}/task/*/stat"):
        try:
            comm, fields = open(stat).read().rsplit(")", 1)
        except OSError:
            continue
        name = comm.split("(", 1)[1]
        fields = fields.split()
        per[stat.split("/")[-2]] = (name, int(fields[11]) + int(fields[12]))
    return per


def switches():
    per = {}
    for status in glob.glob(f"/proc/{pid}/task/*/status"):
        try:
            text = open(status).read()
            comm = open(status.replace("status", "comm")).read().strip()
        except OSError:
            continue
        n = sum(int(l.split()[1]) for l in text.splitlines() if "ctxt_switches:" in l)
        tid = status.split("/")[-2]
        per[tid] = (comm, n)
    return per


c0, s0, p0, t0 = cpu(), switches(), thread_cpu(), time.monotonic()
time.sleep(seconds)
c1, s1, p1, t1 = cpu(), switches(), thread_cpu(), time.monotonic()
elapsed = t1 - t0

threads = {}
for tid, (comm, n) in s1.items():
    d = n - s0.get(tid, (comm, 0))[1]
    threads[comm] = threads.get(comm, 0) + d
thread_pct = {}
for tid, (name, n) in p1.items():
    thread_pct[name] = thread_pct.get(name, 0) + n - p0.get(tid, (name, 0))[1]
mem = {}
for line in open(f"/proc/{pid}/smaps_rollup"):
    key = line.split(":")[0]
    if key in ("Rss", "Pss", "Pss_Anon", "Pss_File"):
        mem[key] = int(line.split()[1]) / 1024
gpu = {}
for fdinfo in glob.glob(f"/proc/{pid}/fdinfo/*"):
    try:
        text = open(fdinfo).read()
    except OSError:
        continue
    client = total = None
    for line in text.splitlines():
        if line.startswith("drm-client-id:"):
            client = line.split()[1]
        elif line.startswith("drm-total-system0:"):
            # A 0 comes without a unit.
            v, unit = (line.split() + [""])[1:3]
            total = int(v) * {"KiB": 1 / 1024, "MiB": 1, "GiB": 1024}.get(unit, 1 / 1024 / 1024)
    if client and total is not None:
        gpu[client] = total
print(json.dumps({
    "cpu_pct": round((c1 - c0) / tick / elapsed * 100, 3),
    "wakeups_s": round(sum(threads.values()) / elapsed, 2),
    "rss_mb": round(mem["Rss"], 1), "pss_mb": round(mem["Pss"], 1),
    "pss_anon_mb": round(mem["Pss_Anon"], 1), "pss_file_mb": round(mem["Pss_File"], 1),
    "threads": len(s1), "gpu_mb": round(sum(gpu.values()), 1),
    # Wakeups a second and % of a core, of the threads that did the most.
    "busiest": sorted(((round(v / elapsed, 2), k) for k, v in threads.items() if v), reverse=True)[:4],
    "busiest_cpu": sorted(((round(v / tick / elapsed * 100, 2), k) for k, v in thread_pct.items() if v), reverse=True)[:4],
}))
