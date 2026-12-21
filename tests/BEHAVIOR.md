# Perch behavior contract

What Perch does today (C# v2.2.0), written so another implementation can be checked against it.
Each item has an id. `auto` = covered by `tests/parity.py`, `manual` = in the manual checklist at the end
(it needs the mouse, focus or a taskbar setting, so it cannot run invisibly).

## A. Command line (black box, exit code always 0 unless noted)

All files live in the exe's own folder (`<dir>`): `state\`, `usage.json`, `extras.json`.
`PERCH_HOME` (test seam) replaces the user profile folder for the readers: `claude` is looked up at
`%PERCH_HOME%\.local\bin\claude.exe`. `agy` is at `%LOCALAPPDATA%\agy\bin\agy.exe`.
An unknown `--probe` kind (e.g. the removed `go`) exits with code 1.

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

### A4 `--probe claude <out.json>` (auto, fake claude over a real ConPTY)
Starts `claude.exe` in a pseudo console 140×50 with env `PERCH_PROBE=1`, `CLAUDE_CODE_CHILD_SESSION=1`, cwd = parent of `<dir>`
(or `PERCH_CWD`). Up to 45 s: if the last 400 chars of the ANSI-stripped screen contain "Esc to", send ESC, clear, wait 1 s;
stop waiting once the screen contains "shift+tab" (never seen in 45 s → kill, type nothing, out `{}`). Then type `/usage` one char per 50 ms, wait 0.6 s, send CR.
For up to 30 s, every 0.5 s parse the LAST occurrence of "Current session" and of "Current week (all models)":
within 400 chars after each, `(\d+)% used` and optional `Resets (…) (` → reset text converted:
`"Dec 8, 1am"` → `"8 Dec 01:00"`, `"3:30pm"` → `"15:30"`, `"12am"` → `"00:00"`, anything else is kept as is (trimmed).
- Success → out file = `{"session": {"used": S, "reset": "…"}, "week": {"used": W, "reset": "…"}, "at": NOW}` (no `src`), exit 0.
- No screen match in 30 s, or claude.exe missing → out file `{}`, exit 1. The child is always killed; no window appears.
- A login, setup or trust screen while waiting → kill at once, before any Esc, type nothing (Enter there would open a browser sign-in or answer for the user), out `{}`, exit 1.

### A5 `--probe agy <out.json>` (auto, fake agy over a real ConPTY)
Starts `agy.exe` 160×50, cwd = user profile, on a hidden desktop (once more on the normal desktop if agy cannot load user32 there). Waits up to 40 s for "for shortcuts" on screen (none → `error:"timeout"`), types `/usage` (50 ms per char) + CR,
then for up to 30 s parses: section headers are lines ending in `…MODELS` (uppercase); in each section
`Weekly Limit Remaining` and `Five Hour Limit Remaining` blocks give `percent` (`\d+(\.\d+)?%`) and
`Refreshes in 3d 4h 5m` → `resets_at = now + seconds` (null when absent). Stops early once the first two groups both have a five-hour reset OR the footer "Within each group" is on screen
(a full pool shows no "Refreshes in").
- Output `{"updated": now, "agy": {"ok": true, "groups": [{"group","weekly":{percent,resets_at},"five_hour":{…}}…], "error": null}}`, exit 0.
- agy missing → `ok:false, error:"agy_missing"`; nothing parsed → `ok:false, error:"timeout"`; exit 1.
- agy flashes its login menu at every start before loading the saved token: that is ignored. A login menu ("not signed in" / "Select login method") still up after 8 s without the prompt → kill, type nothing, `ok:false, error:"login"`, exit 1. Perch then says "Antigravity is signed out" once.

### A6 `--lang tr|en` (auto, restores the user's value afterwards)
Writes HKCU\Software\Perch `Lang` = "tr" or "en" and exits. Default (no value) is English.

### A7 `--shot <out.png> [tr|en] [busy]` (auto)
Renders 14 rows of 920×40 (sleep, tea, book, butterfly, wave, think, tool, wait, done, pet, yawn, bubbles, star, focus; 920×560) into one PNG, using
`<dir>\usage.json` and `extras.json`; no window. `tr` forces Turkish. `busy` (third arg, e.g. `--shot out.png en busy`) marks both cards as refreshing at a fixed t where the logo hop and
the shimmer sweep are mid-way, and slides the Gemini card out in every row (visual check only). Checked by geometry, not by exact pixels (see C).

### A8 Single instance (auto, only while a Perch is already running)
Mutex `PerchTaskbarClaude`. A second normal start exits within 2 s with code 0 and shows nothing.
(Implementations must use the same mutex name, so two Perches can never run together.)

## B. The live window (auto, against the running instance, read-only checks)

- B1 Placement: window rect = (TrayNotifyWnd.left − 920 − 8, taskbar.top, 920, taskbar.height). Primary monitor, bottom taskbar.
- B2 Styles: WS_EX_TOOLWINDOW, WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_EX_LAYERED; no taskbar button; never takes focus.
- B3 See-through and click-through: while the cursor is away from the mascot and the cards, Perch has WS_EX_TRANSPARENT,
  so `WindowFromPoint` anywhere in its rect returns the taskbar (or its child), never Perch (color-key hit testing alone let the
  empty part swallow taskbar clicks). While the cursor is over the mascot or the cards, the style is off and those spots hit Perch.
- B4 Stays above the taskbar: after the test raises `Shell_TrayWnd` to HWND_TOPMOST, Perch is above it again within 250 ms
  (C# reacts to EVENT_OBJECT_REORDER; it also re-asserts every 500 ms).
- B5 Picks up state files: a `state\parity-test.txt` with `tool|Edit|now` makes Perch busy within 1 s
  (a speech bubble appears left of the cards); deleting it returns to the previous state. (The test uses its own session id and cleans up.)
- B6 Picks up `usage.json` changes within 1 s (the statusline path): the 5 h bar's fill follows the new value.
  (The test restores the user's file afterwards.)
- B7 Resource use (recorded, compared, not pass/fail): working set and private bytes after 60 s awake; working set while asleep;
  CPU % over 60 s asleep and over 30 s busy (`tool` state); GDI and USER handle counts at start and after 10 min (no growth).

## C. Drawing (auto via `--shot`, geometry only)
Card: width 184, right edge at 916 (4 px margin), y 4..36. The one extra card (Gemini) slides out to its left with a 6 px gap
(x 542..726 when fully out).
Rows: label at card.x+25, bar at card.x+45, 42×5 px, centers at y 13 and 27 of the 40 px row.
Bar fill = remaining % (100 − used) × 42 px, but when 0 < left < 100 at least 5 px (the bar height: 2 % shows a small rounded dot; 0 % stays empty), green when used < 60, amber < 85, red otherwise, grey when stale
(Claude older than 20 min, extras older than 40 min). A full, fresh bar has a moving shine. When a row has a drop badge the fill tweens from the old value (left + amount) to the new one over 0.6 s
(ease-out), then is exact; `--shot` renders the `tea` row (which has drop badges) 0.64 s after the change so it shows the settled value.
The percent text fades from the delta color (red/green) back to its normal color (fg, dim when stale) over the badge's 3.5 s.
Logos (left of the labels, centered at card.x+13): Claude card = Perch's tiny mascot, 11×8 px of filled rects (body, two 1 px eyes, side arms, 4 legs, no AA);
Gemini card = four-point sparkle (~11 px, anti-aliased path, flat blue). Stale cards draw both at ~55 %.
Refreshing card (`busy`): the logo hops −round(2·|sin(6t)|) px and both bar tracks show a 14 px white shimmer (alpha ~110) sweeping the 42 px track
(period 0.9 s, row 2 trails by 0.15 s). No spinner arc. A missing percent shows "…" while refreshing.
Countdown text right of the bar; percent right-aligned at card.right − 6. Turkish shows "%84", English "84%". The countdown is anchored at the reading time: once a row's reset has passed it reads `now` and the bar shows that window full (0% used) until the next read.
A stale Claude or Gemini card whose reader needs the user shows two lines (what is wrong, what to do) instead of the numbers (`--shot out.png en --demo-trouble`).
Card order right to left is always Claude, Codex, Gemini; Claude is always shown.
Checks: bar fill length per row and card count/positions match the reference within 1 px; mascot body color (217,119,87) is present in every row; the Claude logo shows body color + dark eyes, the Gemini logo is bluish; a 2 % bar is ≥ 5 px.

## D. Quota scheduling (code review item; too slow to test black-box)
Checked every 500 ms:
- Claude read (`claude /usage`, ~300 MB for 4 s) only if: no quota yet and ≥ 5 min since the last try; or Claude Code was busy
  since the last read and ≥ 5 min passed and usage.json is older than 5 min; or state `done` and ≥ 1.5 min and usage.json older
  than 90 s; or a window's reset time has passed since the read and ≥ 2 min; or ≥ 60 min and usage.json older than 1 h.
- After a failed read (Claude or extras), or one whose window has already ended, the next try is 2, 5, 15, then every 60 min
  (`retry_wait`). When only the user can fix it (setup, folder trust, signed out): 60 min, except that a change of the
  timestamp of `~/.claude/.credentials.json` while Claude is signed out reads at once (`tests/recovery.py`).
- Extras (agy): agy/Antigravity process seen since the last read and ≥ 3 min; or an extras window reset
  and ≥ 2 min; or ≥ 60 min. Process scan every 5 s, ignoring Perch's own probe.
- Hovering the Claude card only slides out the Gemini card (no read). Clicking the cards refreshes both.
- A failed provider keeps its last good block in extras.json.
- Startup: read both, greet, show the extra card for 8 s.
- Never lag a game: every AUTOMATIC read (Claude and extras, incl. the startup read) waits while a full-screen app is in front;
  a deferred startup read is caught up afterwards. With free physical RAM below 700 MB automatic reads come at most every 15 min
  (`hold_read`), and the first one after a start does not wait: on an 8 GB computer RAM can stay below that all day. Reads the user
  triggers (clicking the cards, menu "Refresh quotas") always run at once. `claude` and `agy` child processes run at IDLE_PRIORITY_CLASS.
- When Windows cannot create the hidden desktop (desktop heap full), the reader uses the normal one; ConPTY shows no window.

## E. Scene rules (code review item)
State priority across sessions: wait > tool > think (live = updated < 15 min ago); else `done` if the newest file is < 5 s old,
`idle` < 180 s, else `sleep`; `done` holds at least 3.5 s; files older than 24 h are deleted. `×N` when N sessions are busy.
Asleep and calm → 110 ms frames and the working set is trimmed; hidden → no frames, trimmed. Awake → 40 ms frames.
Hidden while a full-screen window is in front, the taskbar is vertical or auto-hidden.
Quota drop ≥ 2 while idle → "Nom! <name> −N%"; Claude 5 h drop > 30 → confetti + "Quota reset!".
Once per Claude window (5 h, week), in a quiet moment (not focus, asleep or waiting): ≥ 90 % used → "Claude N% left" plus the other
tool with the most left if that is ≥ 20 %; else, when it would end more than 10 % of the window before its reset (≥ 10 % used and
≥ 30 min / 1 day into it) → "At this pace, out by HH:MM". The same forecast turns that countdown amber on every card (`--demo-pace`).

## Manual checklist (needs mouse, focus or taskbar settings)
- M1 Hovering the Claude card slides out Gemini; leaving hides it after ~1 s.
- M2 Clicking the card refreshes both (spinner on cards).
- M3 Clicking Claude: hearts + a pet line.
- M4 Right click menu: Refresh, Tea break, Start with Windows (toggles HKCU Run "Perch"), Language (English/Türkçe), Quit. Turkish labels after switching.
- M5 Tooltip text (EN/TR) for Claude and Gemini incl. the Antigravity Claude/GPT pool line.
- M6 Full-screen video: Perch hides, comes back after; no quota read starts while it is full-screen.
- M7 Taskbar auto-hide on: Perch hides with it.
- M8 Hovering a taskbar app (thumbnail preview): Perch does not blink.
- M9 Eyes follow the mouse; waves when the mouse comes back after 25 s away.
