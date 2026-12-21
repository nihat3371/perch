<p align="center"><img src="docs/banner.png" alt="Perch"></p>

# Perch

**A tiny Windows taskbar companion for Claude Code, Codex and Antigravity.**

Perch follows the tools you use. Claude has its familiar orange mascot, Codex is a violet cloud with a prompt for a face, and Antigravity is a floating blue star. When more than one tool is active, the pets travel together. Click the lead pet to interact. Claude permission requests take priority.

![Three providers](docs/providers.png)

## Primary quota

Right-click Perch and choose **Primary quota**. The Claude card is always there. Auto keeps one more card open next to it when Codex or Antigravity is what you have been using most. You can also choose Claude, Codex or Antigravity yourself. Cards never trade places: Claude is on the right, then Codex, then Gemini. Pinning a provider affects the card only. The active pet still follows the work. A provider without quota data may temporarily fall back to another available card.

Hover to see more cards. The blue cloud identifies Codex. If Claude's weekly allowance is exhausted, the five-hour bar shows zero available and a weekly cap label. This does not change the raw usage cache.

## What it does

- Reads Claude Code hook events, so every session counts: the terminal, the desktop app, the IDE plugins. If two sessions work at once, it shows `×2`.
- When idle it keeps itself busy: walks around, drinks tea, reads a book, chases a butterfly, blows soap bubbles, yawns before a nap, makes a wish on a shooting star at night, says something now and then. Its eyes follow your mouse.
- When a session waits for your permission, Perch jumps and waves. Click it then and that session's window comes to the front. Otherwise a click pets it. Hover the quota card to see all quotas and how old each reading is, click it to refresh them.
- The bars show what is left: full when the window is fresh, shrinking as you spend. Next to each bar is a live countdown to its reset (`2h 15m`, `3d 4h`). A full bar shines, so you know it is time to put it to work. When a quota changes, the bar slides to the new value and the card shows how much went or came back (`−2`, `+5`). While a card refreshes, its logo hops and a shimmer runs over the bars. When the 5-hour window resets, confetti.
- It watches your pace. When a window would run out well before its reset, that countdown turns amber and Perch tells you once when (`At this pace, out by 03:40`). At 10% left it also tells you which other tool still has room (`Claude 8% left · Codex 76%`).
- Focus mode (right click → *Focus mode*: Auto, On, Off). On Auto, after about 20 minutes of steady work in the same app Perch puts on headphones and keeps quiet: no walking, no chatter, no confetti. It still tells you when a session needs permission. It switches off after 2 minutes away or a minute in another app.
- Stars come out at night.
- It hides while a full-screen app is in front, so it never sits on top of a video.
- If it cannot read the Claude quota because Claude Code is stuck on its first-run setup, a folder trust prompt or a logged-out screen, the card says what to do instead of showing old numbers. After you sign in, the quota comes back by itself within seconds.
- A single Rust executable, 523 KB. It slows down while asleep and stops drawing while hidden.

The UI is in English. Turkish is under right click → *Language*, or run `Perch.exe --lang tr` once.

## Profiles

Hover the quota area to see Codex. Right-click Perch and open **Codex profiles** to select Auto, choose a specific profile, pin the card or stop reading Codex logs. A profile with nothing left shows when it comes back. The small dots under the cloud show which profile the card belongs to. Auto shows the profile in use, else the one with the most left. The card shows the remaining five-hour and weekly allowances recorded in local session logs. An em dash means no current value. Run `Perch.exe --doctor` from a terminal with output redirected to a file for a local summary.

Profiles represent separate data folders. Perch never switches logins. Activity includes all monitored profiles. New Codex sessions may take about 24 seconds to appear. A pending Claude permission request takes priority. Click the pet when several requests are waiting to choose a window.

For multiple Claude configurations, register `--hook --profile work` and `--status --profile work` in the matching configuration. Use a different name for each one. The default Claude setup supplies the Claude card. Named quotas appear in the tooltip. You can preview the changes with PowerShell 7 before opting in.

```powershell
./Setup-Perch.ps1 -ConfigDir "$HOME/.claude-work" -Profile work -StatusLine
./Setup-Perch.ps1 -Action Install -ConfigDir "$HOME/.claude-work" -Profile work -StatusLine
./Setup-Perch.ps1 -Action Undo -ConfigDir "$HOME/.claude-work"
```

The helper preserves an existing status line. If that command belongs to another tool, configure forwarding separately to populate named quotas. Undo checks for later edits before restoring the backup.

## Activity signals

Claude uses hook events. Codex uses local task events. Antigravity activity is estimated from recent writes to local conversation files. Long pauses between writes may briefly hide the star, and a background write may briefly wake it. Perch reads file timestamps for this estimate. It does not open Antigravity conversation databases.

## How the quota is read

There is no public API for the subscription quota. Perch opens `claude` in a hidden terminal (Windows' own ConPTY, on an invisible desktop), types `/usage` and reads the numbers off the screen. This makes no model call and costs nothing. It takes about 4 seconds, and Perch only does it when the numbers can have changed: every 5 minutes while Claude Code is working, right after a reply, when a window resets, and once an hour as a fallback (for use on other devices). A failed read is repeated after 2, 5 and 15 minutes, then hourly.

Better still, set Perch as your status line (step 4 below). Claude Code hands every status line command the 5-hour and weekly usage it already gets back from the API, so while you use Claude Code in a terminal the quota updates on every reply for free, and Perch skips the hidden `claude` run (about 500 MB for 4 seconds). The desktop app does not run status line commands, so sessions there still use the hidden read.

If you use it, Perch also reads Gemini quota from Antigravity (`agy` → `/usage`, the same way). It does so every 3 minutes while agy is running, when a window resets, and once an hour otherwise. The Gemini card slides out for 25 seconds when its numbers go up or down, and whenever you hover the cards. Clicking the card refreshes both. Without agy the Gemini card stays hidden.

Automatic reads wait while a full-screen app (a game, a video) is in front, come at most every 15 minutes when free RAM is under 700 MB, and the readers run at idle priority, so they never make a game stutter. A click still refreshes right away.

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

- It sits just left of the tray and is 920 px wide (the quota cards take 202 px, 392 px with one extra card, 582 px with two). Everything except Claude and the cards is see-through and click-through, so the taskbar shows behind it and app buttons under it still work.
- A vertical taskbar is not supported. With an auto-hiding taskbar, Perch hides along with it.
- `Perch.exe --shot out.png` draws every state into one image without opening a window.
- `Perch.exe --probe claude|agy out.json` runs one quota reader and writes what it found.
- The source is in `rs/`. Up to v2.2 Perch was C# (`Perch.cs`, in the git history). `tests/parity.py --exe Perch.exe` checks any build against the behavior written down in `tests/BEHAVIOR.md`, with fake `claude`/`agy` programs and a fixture database, so it never touches your real quota or files. Add `--live` to check the running window too. `tests/recovery.py` checks that a failed or signed-out read recovers by itself.

- Started from an editor, an agent or a terminal, Perch restarts itself through the Windows shell, so closing that app does not close Perch.

## License

MIT
