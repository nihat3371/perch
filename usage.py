# Reads Claude's quota by opening `claude` in a hidden terminal and typing /usage.
# No API call, costs nothing. Writes usage.json next to this file.
import json, os, re, sys, threading, time
from pathlib import Path
from winpty import PtyProcess

HERE = Path(__file__).resolve().parent
EXE = str(Path.home() / ".local/bin/claude.exe")
# claude must not stop at its "trust this folder?" prompt: run it from a folder you already trust
CWD = os.environ.get("PERCH_CWD", str(HERE.parent))
ANSI = re.compile(r"\x1b\[[0-9;?<>=]*[a-zA-Z]|\x1b\][^\x07]*\x07|\x1b[=>]")
MON = "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split()
AY = "Oca Şub Mar Nis May Haz Tem Ağu Eyl Eki Kas Ara".split()


def clock(t):
    m = re.match(r"(\d{1,2})(?::(\d\d))?\s*(am|pm)", t.strip())
    if not m:
        return t.strip()
    h, mi = int(m[1]) % 12, int(m[2] or 0)
    if m[3] == "pm":
        h += 12
    return f"{h:02d}:{mi:02d}"


def nice(reset):
    m = re.match(r"([A-Z][a-z]{2}) (\d+), (.+)", reset)
    if m and m[1] in MON:
        return f"{m[2]} {AY[MON.index(m[1])]} {clock(m[3])}"
    return clock(reset)


def block(text, title):
    i = text.rfind(title)
    if i < 0:
        return None
    part = text[i:i + 400]
    p = re.search(r"(\d+)% used", part)
    r = re.search(r"Resets ([^(\n]+?)\s*\(", part)
    if not p:
        return None
    return {"used": int(p[1]), "reset": nice(r[1]) if r else ""}


def main():
    env = dict(os.environ, PERCH_PROBE="1", CLAUDE_CODE_CHILD_SESSION="1")
    p = PtyProcess.spawn(EXE, dimensions=(50, 140), cwd=CWD, env=env)
    ch = []

    def rd():
        while True:
            try:
                ch.append(p.read(65536))
            except Exception:
                break

    threading.Thread(target=rd, daemon=True).start()
    J = lambda: ANSI.sub("", "".join(ch))
    out = {}
    try:
        t0 = time.time()
        while time.time() - t0 < 25:
            time.sleep(0.25)
            if "Esc to" in J()[-400:]:  # startup dialog: dismiss
                p.write("\x1b")
                ch.clear()
                time.sleep(1)
            if "shift+tab" in J():
                break
        time.sleep(1)
        for c in "/usage":
            p.write(c)
            time.sleep(0.05)
        time.sleep(0.6)
        p.write("\r")
        while time.time() - t0 < 40:
            time.sleep(0.5)
            t = J()
            s, w = block(t, "Current session"), block(t, "Current week (all models)")
            if s and w:
                out = {"session": s, "week": w, "at": int(time.time())}
                break
    finally:
        try:
            p.terminate(force=True)
        except Exception:
            pass
    if out:
        (HERE / "usage.json").write_text(json.dumps(out), encoding="utf-8")
    print(json.dumps(out))
    return 0 if out else 1


if __name__ == "__main__":
    sys.exit(main())
