"""Live recovery checks with a fake claude and a sandboxed home. The test copy never shows on the taskbar
(PERCH_HIDDEN), so your own Perch can keep running. Run login and retry one after the other.

python tests/recovery.py login|retry [--exe Perch.exe]
  login: signed out is not retried in a loop, and signing in brings the quota back by itself (~35 s)
  retry: one failed read is repeated after 2 minutes, not an hour later (~2.5 min)
"""
import json, shutil, subprocess, sys, time
from pathlib import Path

import parity

which = sys.argv[1]
src = sys.argv[sys.argv.index("--exe") + 1] if "--exe" in sys.argv else "Perch.exe"

h = parity.Harness(Path(src), None, 5.0)
root, exe, env = h.make_sandbox(subdir="app")
env["PERCH_HIDDEN"] = "1"
bindir = root / "home/.local/bin"
bindir.mkdir(parents=True)
claude = bindir / "claude.exe"
usage = exe.parent / "usage.json"
creds = root / "home/.claude/.credentials.json"
creds.parent.mkdir(parents=True)
creds.write_text("{}")


def mode(name):
    cfg = {"mode": name, "screen_file": str(parity.FIXTURES_DIR / "claude-usage.txt")}
    (bindir / "fake.json").write_text(json.dumps(cfg), encoding="utf-8")


def until(cond, secs):
    t0 = time.time()
    while time.time() - t0 < secs:
        if cond():
            return time.time() - t0
        time.sleep(0.2)
    raise AssertionError(f"nothing after {secs} s")


running = lambda: bool(parity.any_process_matching_path(claude))
try:
    fake = h.compile_fake("FakeClaude.cs", "FakeClaude.exe")
    shutil.copy2(fake, claude)
    mode("login" if which == "login" else "hang")
    subprocess.Popen([str(exe)], env=env, cwd=exe.parent)
    if which == "login":
        until(running, 10)
        until(lambda: not running(), 15)
        t0 = time.time()
        while time.time() - t0 < 12:
            assert not running(), "signed-out claude was started again"
            time.sleep(0.2)
        mode("normal")
        creds.write_text('{"changed": 1}')
        print(f"PASS signed in: quota back after {until(usage.exists, 20):.0f} s")
    else:
        # the first read is put off while memory is low, so wait until it is really seen
        until(running, 60)
        t0 = time.time()
        until(lambda: not running(), 60)
        assert not usage.exists(), "the first read should have failed"
        mode("normal")
        until(usage.exists, 150)
        dt = time.time() - t0
        assert 110 < dt < 150, f"expected the second read after about 2 min, got {dt:.0f} s"
        print(f"PASS failed read repeated: quota back {dt:.0f} s after the failed one started")
finally:
    for p in (exe, claude):
        for pid in parity.any_process_matching_path(p):
            subprocess.run(["taskkill", "/F", "/PID", str(pid)], capture_output=True)
    time.sleep(0.5)
    shutil.rmtree(root, ignore_errors=True)
    h.close()
