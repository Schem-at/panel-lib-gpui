#!/usr/bin/env python3
"""Cross-version in-game smoke test: one dev client per Minecraft version, all at once, driven by DevDriver.

Builds the versions, starts the clients with MC-Inspector's fleet.py (own game dir, world and port each), runs the
same input script on every client through DevDriver (works on versions without MC-Inspector, e.g. 26.3), then checks
the overlay and demo state each client reports and saves screenshots. Versions with Minecraft's Vulkan renderer
(26.3+) run twice, once with OpenGL and once with Vulkan.

  scripts/smoke.py                          # every version
  scripts/smoke.py --versions 26.1,26.3     # some
  scripts/smoke.py --skip-build --keep      # reuse the last build, leave the clients running

Another mod that bundles panel-lib-gpui runs through the same harness with its own project, steps and checks:

  scripts/smoke.py --project ~/code/mymod --module :fabric: --versions-dir ~/code/mymod/fabric/versions \
      --steps mymod-steps.txt --expect-panel mymod:browse

Needs: MC-Inspector's scripts/fleet.py (--fleet-py or $FLEET_PY) and a world per version saved by that version
(--worlds <dir>/<version>/<world>), so no upgrade/downgrade prompt appears. Exit code 0 when every version passes.
"""
import argparse, json, os, re, subprocess, sys, threading, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FABRIC = os.path.join(ROOT, "fabric")
VERSIONS = ["1.21.8", "1.21.9", "1.21.10", "1.21.11", "26.1", "26.2", "26.3"]

# Window coordinates are for Minecraft's default 854x480 window. Numbers are pauses in ms.
STEPS = [
    "key 74", 1000,              # J: open the overlay
    "open demo:main", 1000,
    "shot {out}/{v}-overlay.png",
    "click 101 15", 500,         # menu bar: open the menu
    "shot {out}/{v}-menu.png",
    "click 101 15", 300,         # close it
    "click 233 320", 300,        # focus the text field
    "text Hi 26!", 300,
    "key 259", 300,              # backspace
    "click 112 169", 500,        # increment the counter
    "shot {out}/{v}-input.png", 500,
    "open dash:perf", 1500,      # docks right: the game shrinks into the game panel
    "shot {out}/{v}-docked.png", 500,
    "state",
]


def read_steps(path):
    """One driver command per line; a bare number is a pause in ms; blank lines and # comments are skipped."""
    steps = []
    with open(path) as f:
        for line in f:
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            steps.append(int(line) if line.isdigit() else line)
    return steps


def sh(cmd, **kw):
    print("+ " + " ".join(cmd), flush=True)
    return subprocess.call(cmd, **kw)


def fleet(a, *args):
    return [sys.executable, a.fleet_py, "--dir", a.dir] + list(args)


def alive(pid):
    if os.name == "nt":   # os.kill(pid, 0) would send CTRL_C_EVENT there
        import ctypes
        k = ctypes.windll.kernel32
        h = k.OpenProcess(0x1000, False, pid)   # PROCESS_QUERY_LIMITED_INFORMATION
        if not h:
            return False
        code = ctypes.c_ulong()
        ok = k.GetExitCodeProcess(h, ctypes.byref(code))
        k.CloseHandle(h)
        return bool(ok) and code.value == 259   # STILL_ACTIVE
    try:
        os.kill(pid, 0)
        return True
    except OSError:
        return False


def log_of(a, idx):
    return os.path.join(a.dir, str(idx), "client.log")


def last_line(path):
    try:
        with open(path, errors="replace") as f:
            lines = [l.strip() for l in f if l.strip()]
        return lines[-1][:160] if lines else "(empty log)"
    except OSError:
        return "(no log)"


def drive(a, inst, out, results):
    v, idx = inst["label"], inst["index"]
    drv = os.path.join(inst["dir"], "driver.txt")
    with open(drv, "a") as f:
        for s in a.steps:
            if isinstance(s, int):
                time.sleep(s / 1000)
                continue
            f.write(s.format(out=out, v=v) + "\n")
            f.flush()
            time.sleep(0.3)
    deadline = time.time() + 30
    state, failed = None, []
    while time.time() < deadline:
        with open(log_of(a, idx), errors="replace") as f:
            text = f.read()
        failed = re.findall(r"\[driver\] failed: (.*)", text)
        m = re.findall(r"\[driver\] state: (\{.*)", text)
        if m:
            state = json.loads(m[-1])
            break
        time.sleep(0.5)
    problems = ["driver failed: " + x for x in failed]
    if state is None:
        problems.append("no state reported")
    else:
        ov, demo = state["overlay"], state["demo"]
        if not ov.get("open"):
            problems.append("overlay not open")
        for pid in a.expect_panel:
            if not (ov.get("panels") or {}).get(pid):
                problems.append("panel %s not open" % pid)
        if a.demo_checks:
            if demo.get("counter", 0) < 1:
                problems.append("counter %s" % demo.get("counter"))
            if demo.get("name") != "Hi 26":
                problems.append("text field %r" % demo.get("name"))
            if not (ov.get("viewport") or {}).get("active"):
                problems.append("game not shrunk into the dock (viewport %s)" % ov.get("viewport"))
    results[idx] = (v, problems)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--versions", default=",".join(VERSIONS))
    ap.add_argument("--project", default=FABRIC, help="Gradle build to prepare (default: this repo's fabric build)")
    ap.add_argument("--module", default=":", help="task path prefix of the per-version projects, e.g. :fabric:")
    ap.add_argument("--versions-dir", default=os.path.join(FABRIC, "versions"), help="the per-version project dirs")
    ap.add_argument("--steps", help="driver steps file (default: the demo steps and checks built into this script)")
    ap.add_argument("--expect-panel", action="append", default=[], help="panel id that must be open at the end")
    ap.add_argument("--fleet-py", default=os.environ.get("FLEET_PY", os.path.expanduser("~/code/mc-inspector-fleet/scripts/fleet.py")))
    ap.add_argument("--worlds", default=os.path.expanduser("~/fleet-worlds"), help="<dir>/<version>/<world>")
    ap.add_argument("--world-name", default="New World")
    ap.add_argument("--options", help="options.txt to seed the clients with (default: light settings for many clients)")
    ap.add_argument("--dir", default=os.path.expanduser("~/fleet/smoke"), help="fleet dir")
    ap.add_argument("--out", default=os.path.join(ROOT, "build", "smoke"), help="screenshots")
    ap.add_argument("--skip-build", action="store_true")
    ap.add_argument("--keep", action="store_true", help="leave the clients running")
    ap.add_argument("--no-vulkan", action="store_true", help="skip the extra Vulkan client of 26.3 and later")
    ap.add_argument("--timeout", type=float, default=300, help="seconds for every client to reach the world")
    ap.add_argument("--vm", action="append", default=[], help="extra JVM argument for every client, written --vm=-Dname=value")
    a = ap.parse_args()
    versions = [v for v in a.versions.split(",") if v]
    a.demo_checks = not a.steps
    a.steps = read_steps(a.steps) if a.steps else STEPS
    a.out = os.path.abspath(a.out)   # the clients resolve driver paths against their own game dirs
    os.makedirs(a.out, exist_ok=True)
    os.makedirs(a.dir, exist_ok=True)
    if not a.options:
        a.options = os.path.join(a.dir, "smoke-options.txt")
        with open(a.options, "w") as f:
            f.write("renderDistance:6\nsimulationDistance:5\nenableVsync:false\nmaxFps:60\nnarrator:0\n"
                    "realmsNotifications:false\nmenuBackgroundBlurriness:0\n")
    t = {"start": time.time()}

    if not a.skip_build:
        prepare = fleet(a, "prepare", "--project", a.project, *[a.module + v for v in versions])
        # Parallel Kotlin compiles of several Stonecutter versions now and then fail on a missing reference that a
        # second run (nothing else changed) compiles fine, so retry once before giving up.
        if sh(prepare) != 0 and sh(prepare) != 0:
            sys.exit("build failed")
    t["built"] = time.time()

    if os.path.exists(os.path.join(a.dir, "fleet.json")):
        subprocess.call(fleet(a, "stop"), stdout=subprocess.DEVNULL)
        time.sleep(2)
        os.remove(os.path.join(a.dir, "fleet.json"))
    # Every version with OpenGL, plus one Vulkan client per version that has Minecraft's Vulkan renderer (26.3+).
    targets = [(v, False) for v in versions]
    if not a.no_vulkan:
        targets += [(v, True) for v in versions if tuple(int(x) for x in v.split(".")) >= (26, 3)]
    def launch(v, vulkan):
        cmd = fleet(a, "launch", "--append", "--count", "1", "--stagger", "0.5",
                    "--loom", os.path.join(a.versions_dir, v),
                    "--world", os.path.join(a.worlds, v, a.world_name),
                    "--vm=-Dpanellib.gpui.driver={dir}/driver.txt")
        cmd += ["--options", a.options] + ["--vm=" + v for v in a.vm]
        if os.name == "nt" and tuple(int(x) for x in v.split(".")) >= (26, 3):
            # 26.3 on Windows crashes about one start in four while its worker threads compile shaders in parallel
            # (heap corruption or access violations with shaderc/glslang on the stack; also without this library).
            # One background worker avoids it.
            cmd.append("--vm=-Dmax.bg.threads=1")
        # --graphicsBackend, because the options.txt preference is reset after an unclean start (any fresh game dir).
        cmd += ["--arg=--graphicsBackend", "--arg=" + ("vulkan" if vulkan else "opengl")] if tuple(int(x) for x in v.split(".")) >= (26, 3) else []
        if sh(cmd) != 0:
            sys.exit("launch failed for " + v)
        with open(os.path.join(a.dir, "fleet.json")) as f:
            inst = json.load(f)["instances"][-1]
        inst["label"] = v + ("-vulkan" if vulkan else "")
        inst["target"] = (v, vulkan)
        open(os.path.join(inst["dir"], "driver.txt"), "w").close()
        return inst

    insts = [launch(v, vulkan) for v, vulkan in targets]
    retried = {}

    # In the world: the integrated server logs the player joining.
    deadline = time.time() + a.timeout
    joined = {}
    dead = set()
    while time.time() < deadline and len(joined) + len(dead) < len(insts):
        # Hyprland or Windows: windows in a grid, none covering another (no-op elsewhere).
        subprocess.call(fleet(a, "tile"), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for inst in insts:
            if inst["index"] in joined or inst["index"] in dead:
                continue
            if not alive(inst["pid"]):
                dead.add(inst["index"])
                why = last_line(log_of(a, inst["index"]))
                print("%s died before reaching the world: %s" % (inst["label"], why), flush=True)
                # Once per client: rare startup deaths (a SIGKILL with no OOM record was seen) should not fail the run.
                if inst["label"] not in retried:
                    retried[inst["label"]] = why
                    insts.append(launch(*inst["target"]))
                continue
            try:
                with open(log_of(a, inst["index"]), errors="replace") as f:
                    if " joined the game" in f.read():
                        joined[inst["index"]] = time.time() - t["built"]
            except OSError:
                pass
        time.sleep(1)
    t["joined"] = time.time()
    time.sleep(3)   # first frames in the world

    results = {}
    threads = [threading.Thread(target=drive, args=(a, i, a.out, results)) for i in insts if i["index"] in joined]
    for th in threads:
        th.start()
    for th in threads:
        th.join()
    t["tested"] = time.time()

    ok = True
    print("\n%-14s %-6s %s" % ("client", "boot", "result"))
    final = {}
    for inst in insts:   # a relaunched client replaces the one that died
        final[inst["label"]] = inst
    for inst in final.values():
        idx, v = inst["index"], inst["label"]
        if v in retried:
            print("%-14s        (relaunched; first try: %s)" % (v, retried[v]))
        if idx not in joined:
            ok = False
            print("%-14s %-6s FAIL  never reached the world (see %s)" % (v, "-", log_of(a, idx)))
            continue
        problems = results.get(idx, (v, ["no result"]))[1]
        ok &= not problems
        print("%-14s %-6s %s" % (v, "%.0fs" % joined[idx], "PASS" if not problems else "FAIL  " + "; ".join(problems)))
    print("\nbuild %.0fs, start to all in world %.0fs, test %.0fs; screenshots in %s" % (
        t["built"] - t["start"], t["joined"] - t["built"], t["tested"] - t["joined"], a.out))
    if not a.keep:
        subprocess.call(fleet(a, "stop"), stdout=subprocess.DEVNULL)
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
