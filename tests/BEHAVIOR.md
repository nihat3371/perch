# Perch behavior contract

What Perch does today (C# v2.2.0), written so another implementation can be checked against it.
Each item has an id. `auto` = covered by `tests/parity.py`, `manual` = in the manual checklist at the end
(it needs the mouse, focus or a taskbar setting, so it cannot run invisibly).

## A. Command line (black box, exit code always 0 unless noted)

All files live in the exe's own folder (`<dir>`): `state\`, `usage.json`, `extras.json`.
`PERCH_HOME` (test seam) replaces the user profile folder for the readers: `claude` is looked up at
`%PERCH_HOME%\.local\bin\claude.exe`, OpenCode at `%PERCH_HOME%\.opencode-cli\opencode\opencode.db` and
`%PERCH_HOME%\.local\share\opencode\opencode.db`. `agy` is at `%LOCALAPPDATA%\agy\bin\agy.exe`.

### A1 `--hook` (auto)
Reads one Claude Code hook event (JSON) from stdin and writes `<dir>\state\<session_id>.txt` = `state|detail|unix_seconds|hwnd`
(4th field is the ancestor window HWND in decimal, or `0` if not found; optional for readers, which accept 3 or 4 fields).
- `session_id` keeps only `[A-Za-z0-9_-]`; empty after that → nothing written.
- `UserPromptSubmit`, `PostToolUse` → `think||t|hwnd`
- `PreToolUse` → `tool|<tool_name>|t|hwnd`
- `PermissionRequest` → `wait||t|hwnd`
- `Notification` whose `message` contains "permission" (any case) → `wait||t|hwnd`; other notifications → nothing
- `Stop` → `done||t|hwnd`
- `SessionEnd` → the state file is deleted
- any other event, malformed JSON, empty stdin → nothing written, no crash
- env `PERCH_PROBE=1` → nothing at all (the quota probe's own claude must not count)
- the `state` folder is created if missing

### A2 `--status` (auto)
Claude Code statusLine command. stdin JSON; uses `rate_limits.five_hour` and `rate_limits.seven_day`
(`used_percentage` number, `resets_at` unix seconds, or milliseconds if > 1e11).
- Both present → `<dir>\usage.json` becomes exactly
  `{"session": {"used": S, "reset": "HH:mm"}, "week": {"used": W, "reset": "d MMM HH:mm"}, "at": NOW, "src": "statusline"}`
  (S, W rounded to integers, half away from zero; reset times in LOCAL time, English month abbreviations, invariant culture;
  `reset` is "" when `resets_at` is missing or null). Written atomically (temp file + replace).
- stdout (UTF-8, no newline): English `✻ 5h {100-S}%  ·  wk {100-W}% left`, Turkish `✻ 5s %{100-S}  ·  hf %{100-W} kaldı`
  (language from HKCU\Software\Perch `Lang`, see A6).
- Missing `rate_limits` or either block, malformed JSON, UTF-8 BOM in front → no file written, no output, exit 0 (BOM input with data is accepted).

### A3 `--probe go <out.json>` (auto, fixture DB)
Reads the OpenCode SQLite DBs read-only. Rows of table `message(id, data)` where `data` JSON has
`providerID == "opencode-go"`, a numeric `cost`, and `time.created` (ms if > 1e11, else s). Rows from both DB paths are
merged, de-duplicated by `id`; rows with `created` in the future are ignored.
- `five_hour`: walk rows by time; a window starts at the first row and a new one starts at the first row ≥ start + 5 h.
  If now ≥ start + 5 h → `{"percent":100,"spend":0,"limit":12,"resets_at":null,"active":false}`,
  else spend = sum in [start, start+5h), `percent = max(0, 1 - spend/12) * 100`, `resets_at = start + 18000`, `active:true`.
- `week`: Monday 00:00 UTC to next Monday; limit 30; `resets_at` = week end.
- `month`: calendar month in LOCAL time from the 1st 00:00; `{"spend":x,"limit":60}`.
- `models`: this week's spend per `modelID` (missing → "?"), top 3 by cost, descending.
- Output: `{"updated": now, "go": {"ok": true, "data": {five_hour, week, month, models}, "error": null}}`; exit 0.
- No DB at either path → `ok:false`, `data:null`, `error` set, exit 1. A DB without a `message` table → ok with zero spend.

### A4 `--probe claude <out.json>` (auto, fake claude over a real ConPTY)
Starts `claude.exe` in a pseudo console 140×50 with env `PERCH_PROBE=1`, `CLAUDE_CODE_CHILD_SESSION=1`, cwd = parent of `<dir>`
(or `PERCH_CWD`). Up to 25 s: if the last 400 chars of the ANSI-stripped screen contain "Esc to", send ESC, clear, wait 1 s;
stop waiting once the screen contains "shift+tab". Then type `/usage` one char per 50 ms, wait 0.6 s, send CR.
Until 40 s total, every 0.5 s parse the LAST occurrence of "Current session" and of "Current week (all models)":
within 400 chars after each, `(\d+)% used` and optional `Resets (…) (` → reset text converted:
`"Dec 8, 1am"` → `"8 Dec 01:00"`, `"3:30pm"` → `"15:30"`, `"12am"` → `"00:00"`, anything else is kept as is (trimmed).
- Success → out file = `{"session": {"used": S, "reset": "…"}, "week": {"used": W, "reset": "…"}, "at": NOW}` (no `src`), exit 0.
- No screen match in 40 s, or claude.exe missing → out file `{}`, exit 1. The child is always killed; no window appears.

### A5 `--probe agy <out.json>` (auto, fake agy over a real ConPTY)
Starts `agy.exe` 160×50, cwd = user profile. Waits up to 12 s for "shortcuts" or ">" on screen, types `/usage` (50 ms per char) + CR,
then up to 25 s parses: section headers are lines ending in `…MODELS` (uppercase); in each section
`Weekly Limit Remaining` and `Five Hour Limit Remaining` blocks give `percent` (`\d+(\.\d+)?%`) and
`Refreshes in 3d 4h 5m` → `resets_at = now + seconds` (null when absent). Stops early once the first two groups both have a five-hour reset.
- Output `{"updated": now, "agy": {"ok": true, "groups": [{"group","weekly":{percent,resets_at},"five_hour":{…}}…], "error": null}}`, exit 0.
- agy missing → `ok:false, error:"agy_missing"`; nothing parsed → `ok:false, error:"timeout"`; exit 1.

### A6 `--lang tr|en` (auto, restores the user's value afterwards)
Writes HKCU\Software\Perch `Lang` = "tr" or "en" and exits. Default (no value) is English.

### A7 `--shot <out.png> [tr]` (auto)
Renders 14 rows of 920×40 (sleep, tea, book, butterfly, wave, think, tool, wait, done, pet, yawn, bubbles, star, focus; 920×560) into one PNG, using
`<dir>\usage.json` and `extras.json`; no window. `tr` forces Turkish. Checked by geometry, not by exact pixels (see C).

### A8 Single instance (auto, only while a Perch is already running)
Mutex `PerchTaskbarClaude`. A second normal start exits within 2 s with code 0 and shows nothing.
(Implementations must use the same mutex name, so two Perches can never run together.)

## B. The live window (auto, against the running instance, read-only checks)

- B1 Placement: window rect = (TrayNotifyWnd.left − 920 − 8, taskbar.top, 920, taskbar.height). Primary monitor, bottom taskbar.
- B2 Styles: WS_EX_TOOLWINDOW, WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_EX_LAYERED; no taskbar button; never takes focus.
- B3 See-through and click-through: `WindowFromPoint` on an empty spot of Perch's rect (left third, top row) returns the taskbar
  (or its child), not Perch. On the Claude card (x = right − 100, mid height) it returns Perch.
- B4 Stays above the taskbar: after the test raises `Shell_TrayWnd` to HWND_TOPMOST, Perch is above it again within 250 ms
  (C# reacts to EVENT_OBJECT_REORDER; it also re-asserts every 500 ms).
- B5 Picks up state files: a `state\parity-test.txt` with `tool|Edit|now` makes Perch busy within 1 s
  (a speech bubble appears left of the cards); deleting it returns to the previous state. (The test uses its own session id and cleans up.)
- B6 Picks up `usage.json` changes within 1 s (the statusline path): the 5 h bar's fill follows the new value.
  (The test restores the user's file afterwards.)
- B7 Resource use (recorded, compared, not pass/fail): working set and private bytes after 60 s awake; working set while asleep;
  CPU % over 60 s asleep and over 30 s busy (`tool` state); GDI and USER handle counts at start and after 10 min (no growth).

## C. Drawing (auto via `--shot`, geometry only)
Card: width 184, right edge at 916 (4 px margin), y 4..36. Extra cards slide out to its left with a 6 px gap.
Rows: label at card.x+25, bar at card.x+45, 42×5 px, centers at y 13 and 27 of the 40 px row.
Bar fill = remaining % (100 − used) × 42 px, green when used < 60, amber < 85, red otherwise, grey when stale
(Claude older than 20 min, extras older than 40 min). A full, fresh bar has a moving shine.
Countdown text right of the bar; percent right-aligned at card.right − 6. Turkish shows "%84", English "84%".
Checks: bar fill length per row and card count/positions match the reference within 1 px; mascot body color (217,119,87) is present in every row.

## D. Quota scheduling (code review item; too slow to test black-box)
Checked every 500 ms:
- Claude read (`claude /usage`, ~300 MB for 4 s) only if: no quota yet and ≥ 5 min since the last try; or Claude Code was busy
  since the last read and ≥ 5 min passed and usage.json is older than 5 min; or state `done` and ≥ 1.5 min and usage.json older
  than 90 s; or a window's reset time has passed since the read and ≥ 2 min; or ≥ 60 min and usage.json older than 1 h.
- Extras (agy + OpenCode): agy/Antigravity/opencode process seen since the last read and ≥ 10 min; or an extras window reset
  and ≥ 2 min; or ≥ 60 min. Process scan every 5 s, ignoring Perch's own probe.
- Hovering the cards: DeepSeek only, at most every 30 s. Clicking the cards: all three.
- A failed provider keeps its last good block in extras.json.
- Startup: read all, greet, show extra cards for 8 s.

## E. Scene rules (code review item)
State priority across sessions: wait > tool > think (live = updated < 15 min ago); else `done` if the newest file is < 5 s old,
`idle` < 180 s, else `sleep`; `done` holds at least 3.5 s; files older than 24 h are deleted. `×N` when N sessions are busy.
Asleep and calm → 110 ms frames and the working set is trimmed; hidden → no frames, trimmed. Awake → 40 ms frames.
Hidden while a full-screen window is in front, the taskbar is vertical or auto-hidden.
Quota drop ≥ 2 while idle → "Nom! <name> −N%"; Claude 5 h drop > 30 → confetti + "Quota reset!"; crossing 90 % used → warning line.

## Manual checklist (needs mouse, focus or taskbar settings)
- M1 Hovering the Claude card slides out Gemini and DeepSeek; leaving hides them after ~1 s.
- M2 Clicking the card refreshes all three (spinner on cards).
- M3 Clicking Claude: hearts + a pet line.
- M4 Right click menu: Refresh, Tea break, Start with Windows (toggles HKCU Run "Perch"), Language (English/Türkçe), Quit. Turkish labels after switching.
- M5 Tooltip text (EN/TR) incl. Antigravity Claude/GPT pool and DeepSeek month line.
- M6 Full-screen video: Perch hides, comes back after.
- M7 Taskbar auto-hide on: Perch hides with it.
- M8 Hovering a taskbar app (thumbnail preview): Perch does not blink.
- M9 Eyes follow the mouse; waves when the mouse comes back after 25 s away.
