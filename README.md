# Perch

**A small pixel Claude that lives on the empty part of your Windows taskbar.**

It shows what Claude Code is doing right now. While Claude thinks, it shows the spinner. While a tool runs, it runs around. When Claude needs your permission, it jumps. When the work is done, there is confetti. When nothing has happened for 3 minutes, it falls asleep. On the right it shows how much of your Claude quota is left for the 5-hour window and the week.

![Perch in every state](docs/shot.png)

## What it does

- Reads Claude Code hook events, so every session counts: the terminal, the desktop app, the IDE plugins. If two sessions work at once, it shows `×2`.
- When idle it keeps itself busy: walks around, drinks tea, reads a book, chases a butterfly, says something now and then. Its eyes follow your mouse.
- Click it to pet it. Hover the quota card to see all quotas, click it to refresh them.
- The bars show what is left: full when the window is fresh, shrinking as you spend. Next to each bar is a live countdown to its reset (`2h 15m`, `3d 4h`). A full bar shines, so you know it is time to put it to work. When a quota changes, the card flashes and shows how much went or came back (`−2`, `+5`). When the 5-hour window resets, confetti.
- Stars come out at night.
- It hides while a full-screen app is in front, so it never sits on top of a video.
- About 35 MB of RAM and around 1% of one CPU core. It slows down while asleep and stops drawing while hidden.

The UI is in English. Turkish is under right click → *Language*, or run `Perch.exe --lang tr` once.

## How the quota is read

There is no public API for the subscription quota. `usage.py` opens `claude` in a hidden terminal, types `/usage` and reads the numbers off the screen. This makes no model call and costs nothing. It takes about 4 seconds, and Perch only does it when the numbers can have changed: every 5 minutes while Claude Code is working, right after a reply, when a window resets, and once an hour as a fallback (for use on other devices).

If Gauge (a sister app, not published yet) sits next to the `perch` folder (`../Gauge/gauge.py`), Perch also reads Gemini (Antigravity) and DeepSeek (OpenCode Go) quotas from it, every 10 minutes while agy or OpenCode is running, when a window resets, and once an hour otherwise. The Claude card always shows. The other two slide out from behind it for 25 seconds when their numbers go up or down, and whenever you hover the Claude card. Hovering refreshes only what can be read instantly (DeepSeek, from a local database). Clicking the card refreshes all three. Without Gauge you get only the Claude card.

## Setup

Needs Windows 10 or 11, the Claude Code CLI at `~/.local/bin/claude.exe`, and Python 3 with `pywinpty` 2.x (`pip install "pywinpty<3"`; 3.x breaks the `/usage` read). Use a python.org install if you can: Perch runs the readers on a hidden desktop, and the Microsoft Store Python cannot start there, so with only Store Python they run on your normal desktop instead (still windowless).

1. Build it with `powershell -ExecutionPolicy Bypass -File build.ps1` (uses the C# compiler that ships with .NET Framework), or grab `Perch.exe` from the [latest release](../../releases/latest). Keep `usage.py` next to the exe.
2. Run `claude` once in the folder above `perch` and trust it. `usage.py` starts Claude there, and the trust prompt would block it. Set `PERCH_CWD` to use another folder.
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

4. Run `Perch.exe`. Right click it for *Start with Windows*, *Language*, a tea break, or *Quit*.

## Notes

- It sits just left of the tray and is 920 px wide (the quota cards take 202 px, 582 px with all three out). Everything except Claude and the cards is see-through and click-through, so the taskbar shows behind it and app buttons under it still work.
- A vertical taskbar is not supported. With an auto-hiding taskbar, Perch hides along with it.
- `Perch.exe --shot out.png` draws every state into one image without opening a window.

## License

MIT
