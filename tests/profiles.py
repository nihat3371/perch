"""Run with Python 3 from the Perch directory. No live profile writes."""
import datetime as dt
import json, os, shutil, subprocess, tempfile, time
from pathlib import Path

with tempfile.TemporaryDirectory() as temp:
    root = Path(temp)
    exe = Path(shutil.copy2("Perch.exe", root))
    local = root / "local"
    work = local / "CodexProfiles/work/codex-home"
    env = dict(os.environ, PERCH_HOME=temp, LOCALAPPDATA=str(local), CODEX_HOME=str(work))
    def run(*args, payload=None, code=0):
        p = subprocess.run([exe, *args], env=env, input=json.dumps(payload).encode(), capture_output=True, timeout=5)
        assert p.returncode == code, (args, p.returncode)
        return p.stdout.decode("utf8")
    now = int(time.time())
    for home, used in [(root / ".codex", 11), (work, 42)]:
        day = home / "sessions/2026/10/02"
        day.mkdir(parents=True)
        event = dict(timestamp=dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"), type="event_msg",
                     payload=dict(type="token_count",rate_limits=dict(limit_id="codex",primary=dict(window_minutes=300,used_percent=used,resets_at=now+900))))
        (day/"rollout-test.jsonl").write_text(json.dumps(event)+"\n")
    out = run("--doctor")
    assert "Codex profiles: 2" in out and "89%" in out and "58%" in out, out
    print("PASS distinct Codex quotas and duplicate home")
    for name, used in [("team",10),("private",37)]:
        run("--hook","--profile",name,payload=dict(session_id="same",hook_event_name="Stop"))
        run("--status","--profile",name,payload=dict(rate_limits=dict(five_hour=dict(used_percentage=used,resets_at=now+900),seven_day=dict(used_percentage=5,resets_at=now+30000))))
    for name, used in [("team",10),("private",37)]:
        folder = root / "profiles" / ("claude-"+name)
        assert (folder/"state/same.txt").exists()
        assert json.loads((folder/"usage.json").read_bytes())["session"]["used"] == used
    assert not (root/"usage.json").exists()
    print("PASS separate Claude sessions and quota files")
    run("--hook","--profile","../escape",code=2)
    print("PASS invalid profile rejected")

