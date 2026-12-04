<p align="center"><img src="docs/banner.png" alt="Perch"></p>

# Perch

**A small pixel Claude that lives on the empty part of your Windows taskbar.**

It shows what Claude Code is doing right now. While Claude thinks, it shows the spinner. While a tool runs, it runs around. When Claude needs your permission, it jumps. When the work is done, there is confetti. When nothing has happened for 3 minutes, it falls asleep. On the right it shows how much of your Claude quota is left for the 5-hour window and the week.

![Perch in every state](docs/shot.png)

## What it does

- Reads Claude Code hook events, so every session counts: the terminal, the desktop app, the IDE plugins. If two sessions work at once, it shows `×2`.
- When idle it keeps itself busy: walks around, drinks tea, reads a book, chases a butterfly, blows soap bubbles, yawns before a nap, makes a wish on a shooting star at night, says something now and then. Its eyes follow your mouse.
- When a session waits for your permission, Perch jumps and waves. Click it then and that session's window comes to the front. Otherwise a click pets it. Hover the quota card to see all quotas, click it to refresh them.
- The bars show what is left: full when the window is fresh, shrinking as you spend. Next to each bar is a live countdown to its reset (`2h 15m`, `3d 4h`). A full bar shines, so you know it is time to put it to work. When a quota changes, the card flashes and shows how much went or came back (`−2`, `+5`). When the 5-hour window resets, confetti.
- If you are burning through the 5-hour quota fast enough to run out before it resets, the countdown turns into a yellow `out ~16:40`. It uses only the readings Perch already has.
- Focus mode (right click → *Focus mode*: Auto, On, Off). On Auto, after about 20 minutes of steady work in the same app Perch puts on headphones and keeps quiet: no walking, no chatter, no confetti. It still tells you when a session needs permission. It switches off after 2 minutes away or a minute in another app.
- Stars come out at night.
- It hides while a full-screen app is in front, so it never sits on top of a video.
- If it cannot read the Claude quota because Claude Code is stuck on its first-run setup, a folder trust prompt or a logged-out screen, it says so once and the tooltip tells you the fix.
- About 4 MB of private memory and under 1% of one CPU core, in a single 440 KB exe written in Rust. It slows down while asleep and stops drawing while hidden.

The UI is in English. Turkish is under right click → *Language*, or run `Perch.exe --lang tr` once.

## How the quota is read

There is no public API for the subscription quota. Perch opens `claude` in a hidden terminal (Windows' own ConPTY, on an invisible desktop), types `/usage` and reads the numbers off the screen. This makes no model call and costs nothing. It takes about 4 seconds, and Perch only does it when the numbers can have changed: every 5 minutes while Claude Code is working, right after a reply, when a window resets, and once an hour as a fallback (for use on other devices).

Better still, set Perch as your status line (step 4 below). Claude Code hands every status line command the 5-hour and weekly usage it already gets back from the API, so while you use Claude Code in a terminal the quota updates on every reply for free, and Perch skips the hidden `claude` run (about 300 MB for 4 seconds). The desktop app does not run status line commands, so sessions there still use the hidden read.

If you use them, Perch also reads Gemini quota from Antigravity (`agy` → `/usage`, the same way) and DeepSeek spend from OpenCode Go's local database (`opencode.db`, read-only, against the plan's $12 per 5 hours and $30 per week). It does so every 10 minutes while agy or OpenCode is running, when a window resets, and once an hour otherwise. The Claude card always shows. The other two slide out from behind it for 25 seconds when their numbers go up or down, and whenever you hover the Claude card. Hovering refreshes only what can be read instantly (DeepSeek, from a local database). Clicking the card refreshes all three. Without agy or OpenCode you get only the Claude card.

## Setup

Needs Windows 10 (1809 or later) or 11 and the Claude Code CLI at `~/.local/bin/claude.exe`. Nothing else: no Python, no runtime to install.

1. Grab `Perch.exe` from the [latest release](../../releases/latest), or build it with `powershell -ExecutionPolicy Bypass -File build.ps1` (needs Rust with the MSVC toolchain).
2. Run `claude` once in the folder above `perch` and trust it. Perch starts Claude there, and the trust prompt would block it. Set `PERCH_CWD` to use another folder.
3. Add the hooks to `~/.claude/settings.json`, with your own path:

```json
"hooks": {
  "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "\"C:/path/to/perch/Perch.exe\" --hook", "timeout": 5 }] }],
  "PreToolUse":       [{ "matcher": "*", "hooks": [{ "type": "command", "command": "\"C:/path/to/perch/Perch.exe\" --hook", "timeout": 5 }] }],
  "PostToolUse":      [{ "matcher": "*", "hooks": [{ "type": "command", "command": "\"C:/path/to/perch/Perch.exe\" --hook", "timeout": 5 }] }],
  "PermissionRequest":[{ "matcher": "*", "hooks": [{ "type": "command", "command": "\"C:/path/to/perch/Perch.exe\" --hook", "timeout": 5 }] }],
  "Notification":     [{ "hooks": [{ "type": "command", "command": "\"C:/path/to/perch/Perch.exe\" --hook", "timeout": 5 }] }],
  "Stop":             [{ "hooks": [{ "type": "command", "command": "\"C:/path/to/perch/Perch.exe\" --hook", "timeout": 5 }] }],
  "SessionEnd":       [{ "hooks": [{ "type": "command", "command": "\"C:/path/to/perch/Perch.exe\" --hook", "timeout": 5 }] }]
}
```

4. Optional, recommended: add the status line too. It also shows the quota left under the prompt.

```json
"statusLine": { "type": "command", "command": "\"C:/path/to/perch/Perch.exe\" --status", "padding": 0 }
```

5. Run `Perch.exe`. Right click it for *Start with Windows*, *Language*, *Focus mode*, a tea break, or *Quit*.

## Notes

- It sits just left of the tray and is 920 px wide (the quota cards take 202 px, 582 px with all three out). Everything except Claude and the cards is see-through and click-through, so the taskbar shows behind it and app buttons under it still work.
- A vertical taskbar is not supported. With an auto-hiding taskbar, Perch hides along with it.
- `Perch.exe --shot out.png` draws every state into one image without opening a window.
- `Perch.exe --probe claude|agy|go out.json` runs one quota reader and writes what it found.
- The source is in `rs/`. Up to v2.2 Perch was C# (`Perch.cs`, still here as the reference). `tests/parity.py --exe Perch.exe` checks any build against the behavior written down in `tests/BEHAVIOR.md`, with fake `claude`/`agy` programs and a fixture database, so it never touches your real quota or files. Add `--live` to check the running window too.

## License

MIT
