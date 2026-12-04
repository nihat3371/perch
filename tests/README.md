# Perch Parity Test Suite

Black-box test harness that verifies any Perch executable (C# or Rust) against the contract in [BEHAVIOR.md](BEHAVIOR.md).

## Requirements

- Windows with Python 3.12+ (standard library + `ctypes` only; no `pip` installs)
- `.NET Framework 4` `csc.exe` at `%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe` (used to compile the fake `claude.exe` and `agy.exe` test tools on demand into a temporary directory)

## Running

Run from the repository root (`perch/`):

```powershell
# Safe, isolated suite (sections A1-A7 and C) against dev.exe
python tests/parity.py --exe dev.exe

# Run specific sections or individual checks
python tests/parity.py --exe dev.exe --only A1,A3,C
python tests/parity.py --exe dev.exe --only A2.round

# Save machine-readable JSON results (for diffing C# vs Rust runs)
python tests/parity.py --exe dev.exe --json report-cs.json

# Include live window checks (A8, B1-B6) and performance sampling (B7) against the running Perch
python tests/parity.py --exe Perch.exe --live --perf
```

### Flags

- `--exe <path>` (required): Path to the Perch executable under test.
- `--live`: Adds single-instance check (`A8`) and live taskbar window checks (`B1`–`B6`) against an already-running Perch process.
- `--perf`: Adds resource usage sampling (`B7`: working set, private bytes, CPU %, GDI/USER handles). Use `--perf-secs N` to change each sampling window duration (default `5` s).
- `--only <ids>`: Comma-separated check IDs or section prefixes (e.g., `A1,A3` or `A2.round`).
- `--json <path>`: Writes `{id: {"status", "detail", "ms"}}` to the given path.

### Isolation

- Sections `A1`–`A7` and `C` copy the executable into fresh temporary directories and redirect `PERCH_HOME` and `LOCALAPPDATA` to temporary paths so real user files and CLIs are never touched.
- Registry `HKCU\Software\Perch\Lang` is backed up before `A2`/`A6` and restored in a `finally` block.
- Live tests `B5` and `B6` only touch `state\parity-test.txt` and temporarily replace `usage.json` next to the running Perch, restoring the exact original bytes in `finally`. `B5` is skipped if a real Claude session is currently busy.

## Manual Checks

Items that require mouse interaction, window focus, fullscreen playback, or taskbar configuration cannot run invisibly and remain manual. See the **Manual checklist** (`M1`–`M9`) and code-review sections (`D`, `E`) in [BEHAVIOR.md](BEHAVIOR.md#manual-checklist-needs-mouse-focus-or-taskbar-settings).
