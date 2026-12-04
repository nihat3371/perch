#!/usr/bin/env python3
"""Black-box parity test harness for Perch against tests/BEHAVIOR.md.

Standard library + ctypes only (Python 3.12+).
Usage:
    python tests/parity.py --exe <path to Perch.exe> [--live] [--perf] [--only A1,A3] [--json report.json]
"""

from __future__ import annotations

import argparse
import ctypes
from ctypes import wintypes
import datetime
import json
import os
from pathlib import Path
import shutil
import sqlite3
import struct
import subprocess
import sys
import tempfile
import time
import winreg
import zlib

# Ensure UTF-8 output on Windows consoles
if hasattr(sys.stdout, "reconfigure"):
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass

TESTS_DIR = Path(__file__).resolve().parent
FAKES_DIR = TESTS_DIR / "fakes"
FIXTURES_DIR = TESTS_DIR / "fixtures"

MONTHS_EN = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
CREATE_NO_WINDOW = 0x08000000

# ---------------- Win32 / ctypes helpers ----------------

user32 = ctypes.WinDLL("user32", use_last_error=True)
gdi32 = ctypes.WinDLL("gdi32", use_last_error=True)
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
psapi = ctypes.WinDLL("psapi", use_last_error=True)


class RECT(ctypes.Structure):
    _fields_ = [("left", wintypes.LONG), ("top", wintypes.LONG), ("right", wintypes.LONG), ("bottom", wintypes.LONG)]


class POINT(ctypes.Structure):
    _fields_ = [("x", wintypes.LONG), ("y", wintypes.LONG)]


class FILETIME(ctypes.Structure):
    _fields_ = [("dwLowDateTime", wintypes.DWORD), ("dwHighDateTime", wintypes.DWORD)]


class BITMAPINFOHEADER(ctypes.Structure):
    _fields_ = [
        ("biSize", wintypes.DWORD),
        ("biWidth", wintypes.LONG),
        ("biHeight", wintypes.LONG),
        ("biPlanes", wintypes.WORD),
        ("biBitCount", wintypes.WORD),
        ("biCompression", wintypes.DWORD),
        ("biSizeImage", wintypes.DWORD),
        ("biXPelsPerMeter", wintypes.LONG),
        ("biYPelsPerMeter", wintypes.LONG),
        ("biClrUsed", wintypes.DWORD),
        ("biClrImportant", wintypes.DWORD),
    ]


class PROCESS_MEMORY_COUNTERS_EX(ctypes.Structure):
    _fields_ = [
        ("cb", wintypes.DWORD),
        ("PageFaultCount", wintypes.DWORD),
        ("PeakWorkingSetSize", ctypes.c_size_t),
        ("WorkingSetSize", ctypes.c_size_t),
        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
        ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
        ("PagefileUsage", ctypes.c_size_t),
        ("PeakPagefileUsage", ctypes.c_size_t),
        ("PrivateUsage", ctypes.c_size_t),
    ]


class PROCESSENTRY32W(ctypes.Structure):
    _fields_ = [
        ("dwSize", wintypes.DWORD),
        ("cntUsage", wintypes.DWORD),
        ("th32ProcessID", wintypes.DWORD),
        ("th32DefaultHeapID", ctypes.c_void_p),
        ("th32ModuleID", wintypes.DWORD),
        ("cntThreads", wintypes.DWORD),
        ("th32ParentProcessID", wintypes.DWORD),
        ("pcPriClassBase", wintypes.LONG),
        ("dwFlags", wintypes.DWORD),
        ("szExeFile", wintypes.WCHAR * 260),
    ]


WNDENUMPROC = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)

user32.SetProcessDPIAware.restype = wintypes.BOOL
user32.FindWindowW.argtypes = [wintypes.LPCWSTR, wintypes.LPCWSTR]
user32.FindWindowW.restype = wintypes.HWND
user32.FindWindowExW.argtypes = [wintypes.HWND, wintypes.HWND, wintypes.LPCWSTR, wintypes.LPCWSTR]
user32.FindWindowExW.restype = wintypes.HWND
user32.GetWindowRect.argtypes = [wintypes.HWND, ctypes.POINTER(RECT)]
user32.GetWindowRect.restype = wintypes.BOOL
user32.GetWindowLongW.argtypes = [wintypes.HWND, ctypes.c_int]
user32.GetWindowLongW.restype = wintypes.LONG
user32.IsWindowVisible.argtypes = [wintypes.HWND]
user32.IsWindowVisible.restype = wintypes.BOOL
user32.GetParent.argtypes = [wintypes.HWND]
user32.GetParent.restype = wintypes.HWND
user32.GetWindowTextW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
user32.GetWindowTextW.restype = ctypes.c_int
user32.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]
user32.GetWindowThreadProcessId.restype = wintypes.DWORD
user32.EnumWindows.argtypes = [WNDENUMPROC, wintypes.LPARAM]
user32.EnumWindows.restype = wintypes.BOOL
user32.WindowFromPoint.argtypes = [POINT]
user32.WindowFromPoint.restype = wintypes.HWND
user32.GetAncestor.argtypes = [wintypes.HWND, wintypes.UINT]
user32.GetAncestor.restype = wintypes.HWND
user32.GetWindow.argtypes = [wintypes.HWND, wintypes.UINT]
user32.GetWindow.restype = wintypes.HWND
user32.SetWindowPos.argtypes = [
    wintypes.HWND,
    wintypes.HWND,
    ctypes.c_int,
    ctypes.c_int,
    ctypes.c_int,
    ctypes.c_int,
    wintypes.UINT,
]
user32.SetWindowPos.restype = wintypes.BOOL
user32.GetDC.argtypes = [wintypes.HWND]
user32.GetDC.restype = wintypes.HDC
user32.ReleaseDC.argtypes = [wintypes.HWND, wintypes.HDC]
user32.ReleaseDC.restype = ctypes.c_int
user32.GetGuiResources.argtypes = [wintypes.HANDLE, wintypes.DWORD]
user32.GetGuiResources.restype = wintypes.DWORD

gdi32.CreateCompatibleDC.argtypes = [wintypes.HDC]
gdi32.CreateCompatibleDC.restype = wintypes.HDC
gdi32.CreateCompatibleBitmap.argtypes = [wintypes.HDC, ctypes.c_int, ctypes.c_int]
gdi32.CreateCompatibleBitmap.restype = wintypes.HBITMAP
gdi32.SelectObject.argtypes = [wintypes.HDC, wintypes.HGDIOBJ]
gdi32.SelectObject.restype = wintypes.HGDIOBJ
gdi32.BitBlt.argtypes = [
    wintypes.HDC,
    ctypes.c_int,
    ctypes.c_int,
    ctypes.c_int,
    ctypes.c_int,
    wintypes.HDC,
    ctypes.c_int,
    ctypes.c_int,
    wintypes.DWORD,
]
gdi32.BitBlt.restype = wintypes.BOOL
gdi32.GetDIBits.argtypes = [
    wintypes.HDC,
    wintypes.HBITMAP,
    wintypes.UINT,
    wintypes.UINT,
    ctypes.c_void_p,
    ctypes.POINTER(BITMAPINFOHEADER),
    wintypes.UINT,
]
gdi32.GetDIBits.restype = ctypes.c_int
gdi32.DeleteObject.argtypes = [wintypes.HGDIOBJ]
gdi32.DeleteObject.restype = wintypes.BOOL
gdi32.DeleteDC.argtypes = [wintypes.HDC]
gdi32.DeleteDC.restype = wintypes.BOOL

kernel32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
kernel32.OpenProcess.restype = wintypes.HANDLE
kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
kernel32.CloseHandle.restype = wintypes.BOOL
kernel32.QueryFullProcessImageNameW.argtypes = [wintypes.HANDLE, wintypes.DWORD, wintypes.LPWSTR, ctypes.POINTER(wintypes.DWORD)]
kernel32.QueryFullProcessImageNameW.restype = wintypes.BOOL
kernel32.CreateToolhelp32Snapshot.argtypes = [wintypes.DWORD, wintypes.DWORD]
kernel32.CreateToolhelp32Snapshot.restype = wintypes.HANDLE
kernel32.Process32FirstW.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]
kernel32.Process32FirstW.restype = wintypes.BOOL
kernel32.Process32NextW.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]
kernel32.Process32NextW.restype = wintypes.BOOL
kernel32.GetProcessTimes.argtypes = [
    wintypes.HANDLE,
    ctypes.POINTER(FILETIME),
    ctypes.POINTER(FILETIME),
    ctypes.POINTER(FILETIME),
    ctypes.POINTER(FILETIME),
]
kernel32.GetProcessTimes.restype = wintypes.BOOL

psapi.GetProcessMemoryInfo.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESS_MEMORY_COUNTERS_EX), wintypes.DWORD]
psapi.GetProcessMemoryInfo.restype = wintypes.BOOL

TH32CS_SNAPPROCESS = 0x00000002
PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
PROCESS_VM_READ = 0x0010
GWL_EXSTYLE = -20
GA_ROOT = 2
GW_HWNDPREV = 3
HWND_TOPMOST = wintypes.HWND(-1)
SWP_NOSIZE = 0x0001
SWP_NOMOVE = 0x0002
SWP_NOACTIVATE = 0x0010
SRCCOPY = 0x00CC0020
CAPTUREBLT = 0x40000000
DIB_RGB_COLORS = 0
BI_RGB = 0
GR_GDIOBJECTS = 0
GR_USEROBJECTS = 1


def list_processes() -> list[tuple[int, str]]:
    """Return list of (pid, exe_basename)."""
    snap = kernel32.CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
    if snap == wintypes.HANDLE(-1).value or not snap:
        return []
    out: list[tuple[int, str]] = []
    try:
        pe = PROCESSENTRY32W()
        pe.dwSize = ctypes.sizeof(PROCESSENTRY32W)
        if kernel32.Process32FirstW(snap, ctypes.byref(pe)):
            while True:
                out.append((int(pe.th32ProcessID), pe.szExeFile))
                if not kernel32.Process32NextW(snap, ctypes.byref(pe)):
                    break
    finally:
        kernel32.CloseHandle(snap)
    return out


def get_process_image_path(pid: int) -> str | None:
    h = kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
    if not h:
        return None
    try:
        buf = ctypes.create_unicode_buffer(1024)
        size = wintypes.DWORD(len(buf))
        if kernel32.QueryFullProcessImageNameW(h, 0, buf, ctypes.byref(size)):
            return buf.value
        return None
    finally:
        kernel32.CloseHandle(h)


def any_process_matching_path(target_path: Path) -> list[int]:
    norm_target = os.path.normcase(str(target_path.resolve()))
    basename = target_path.name.lower()
    found: list[int] = []
    for pid, name in list_processes():
        if name.lower() != basename:
            continue
        img = get_process_image_path(pid)
        if img and os.path.normcase(os.path.abspath(img)) == norm_target:
            found.append(pid)
    return found


def find_running_perch() -> tuple[int, int, Path] | None:
    """Return (pid, hwnd, exe_path) for the currently running Perch window, or None."""
    perch_pids: list[tuple[int, Path]] = []
    for pid, name in list_processes():
        if name.lower() in ("perch.exe", "dev.exe"):
            img = get_process_image_path(pid)
            if img:
                perch_pids.append((pid, Path(img)))
    if not perch_pids:
        return None

    # Prefer Perch.exe over dev.exe if both somehow exist
    perch_pids.sort(key=lambda x: 0 if x[1].name.lower() == "perch.exe" else 1)

    for pid, img_path in perch_pids:
        found_hwnds: list[tuple[int, int]] = []

        @WNDENUMPROC
        def _cb(hwnd: int, _lparam: int) -> bool:
            wpid = wintypes.DWORD(0)
            user32.GetWindowThreadProcessId(hwnd, ctypes.byref(wpid))
            if wpid.value == pid and user32.IsWindowVisible(hwnd):
                r = RECT()
                if user32.GetWindowRect(hwnd, ctypes.byref(r)):
                    w = r.right - r.left
                    ht = r.bottom - r.top
                    if w >= 100 and ht >= 10:
                        title_buf = ctypes.create_unicode_buffer(64)
                        user32.GetWindowTextW(hwnd, title_buf, 64)
                        prio = 0 if title_buf.value == "Perch" or w == 920 else 1
                        found_hwnds.append((prio, hwnd))
            return True

        user32.EnumWindows(_cb, 0)
        if found_hwnds:
            found_hwnds.sort(key=lambda x: x[0])
            return (pid, found_hwnds[0][1], img_path)
    # Process exists even if window hidden
    return (perch_pids[0][0], 0, perch_pids[0][1])


def capture_screen_rect(x: int, y: int, w: int, h: int) -> list[list[tuple[int, int, int]]]:
    """Capture screen region (x, y, w, h) using BitBlt + CAPTUREBLT -> rows of (r, g, b)."""
    hdc_screen = user32.GetDC(0)
    hdc_mem = gdi32.CreateCompatibleDC(hdc_screen)
    hbmp = gdi32.CreateCompatibleBitmap(hdc_screen, w, h)
    old = gdi32.SelectObject(hdc_mem, hbmp)
    try:
        ok = gdi32.BitBlt(hdc_mem, 0, 0, w, h, hdc_screen, x, y, SRCCOPY | CAPTUREBLT)
        if not ok:
            raise OSError(f"BitBlt failed: {ctypes.get_last_error()}")
        bmi = BITMAPINFOHEADER()
        bmi.biSize = ctypes.sizeof(BITMAPINFOHEADER)
        bmi.biWidth = w
        bmi.biHeight = -h  # top-down
        bmi.biPlanes = 1
        bmi.biBitCount = 32
        bmi.biCompression = BI_RGB
        buf = ctypes.create_string_buffer(w * h * 4)
        lines = gdi32.GetDIBits(hdc_mem, hbmp, 0, h, buf, ctypes.byref(bmi), DIB_RGB_COLORS)
        if lines != h:
            raise OSError(f"GetDIBits returned {lines} expected {h}")
        raw = buf.raw
        rows: list[list[tuple[int, int, int]]] = []
        stride = w * 4
        for ry in range(h):
            off = ry * stride
            row = [(raw[off + rx * 4 + 2], raw[off + rx * 4 + 1], raw[off + rx * 4]) for rx in range(w)]
            rows.append(row)
        return rows
    finally:
        gdi32.SelectObject(hdc_mem, old)
        gdi32.DeleteObject(hbmp)
        gdi32.DeleteDC(hdc_mem)
        user32.ReleaseDC(0, hdc_screen)


# ---------------- Pure-Python PNG Decoder ----------------

def decode_png(path: Path) -> tuple[int, int, int, list[list[tuple[int, int, int]]]]:
    """Decode an 8-bit RGB or RGBA PNG (filters 0-4) using only stdlib + zlib.

    Returns (width, height, color_type, rows) where rows[y][x] = (r, g, b).
    """
    data = path.read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("Invalid PNG signature")
    pos = 8
    width = height = bit_depth = color_type = 0
    idat_parts: list[bytes] = []
    while pos + 8 <= len(data):
        length, ctype = struct.unpack(">I4s", data[pos : pos + 8])
        pos += 8
        chunk = data[pos : pos + length]
        pos += length + 4  # skip CRC
        if ctype == b"IHDR":
            width, height, bit_depth, color_type, comp, filt, interlace = struct.unpack(">IIBBBBB", chunk)
            if bit_depth != 8 or color_type not in (2, 6) or comp != 0 or filt != 0 or interlace != 0:
                raise ValueError(
                    f"Unsupported PNG format: bit_depth={bit_depth}, color_type={color_type}, interlace={interlace}"
                )
        elif ctype == b"IDAT":
            idat_parts.append(chunk)
        elif ctype == b"IEND":
            break

    bpp = 4 if color_type == 6 else 3
    stride = width * bpp
    raw = zlib.decompress(b"".join(idat_parts))
    expected_len = height * (1 + stride)
    if len(raw) != expected_len:
        raise ValueError(f"Decompressed PNG size {len(raw)} != expected {expected_len}")

    def paeth(a: int, b: int, c: int) -> int:
        p = a + b - c
        pa = abs(p - a)
        pb = abs(p - b)
        pc = abs(p - c)
        if pa <= pb and pa <= pc:
            return a
        if pb <= pc:
            return b
        return c

    prev = bytearray(stride)
    rows: list[list[tuple[int, int, int]]] = []
    idx = 0
    for _y in range(height):
        ftype = raw[idx]
        idx += 1
        scan = raw[idx : idx + stride]
        idx += stride
        cur = bytearray(stride)
        if ftype == 0:
            cur[:] = scan
        elif ftype == 1:
            for i in range(stride):
                a = cur[i - bpp] if i >= bpp else 0
                cur[i] = (scan[i] + a) & 0xFF
        elif ftype == 2:
            for i in range(stride):
                cur[i] = (scan[i] + prev[i]) & 0xFF
        elif ftype == 3:
            for i in range(stride):
                a = cur[i - bpp] if i >= bpp else 0
                b = prev[i]
                cur[i] = (scan[i] + ((a + b) >> 1)) & 0xFF
        elif ftype == 4:
            for i in range(stride):
                a = cur[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                cur[i] = (scan[i] + paeth(a, b, c)) & 0xFF
        else:
            raise ValueError(f"Unknown PNG filter type {ftype}")
        prev = cur
        rows.append([(cur[x * bpp], cur[x * bpp + 1], cur[x * bpp + 2]) for x in range(width)])

    return width, height, color_type, rows


# ---------------- Registry Guard (HKCU\Software\Perch\Lang) ----------------

class LangRegGuard:
    KEY_PATH = r"Software\Perch"
    VAL_NAME = "Lang"

    def __init__(self) -> None:
        self.key_existed = False
        self.val_existed = False
        self.orig_val = None
        self.orig_type = None

    def __enter__(self) -> "LangRegGuard":
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, self.KEY_PATH, 0, winreg.KEY_READ) as k:
                self.key_existed = True
                try:
                    self.orig_val, self.orig_type = winreg.QueryValueEx(k, self.VAL_NAME)
                    self.val_existed = True
                except FileNotFoundError:
                    self.val_existed = False
        except FileNotFoundError:
            self.key_existed = False
        return self

    def __exit__(self, *_exc) -> None:
        if self.val_existed:
            with winreg.CreateKey(winreg.HKEY_CURRENT_USER, self.KEY_PATH) as k:
                winreg.SetValueEx(k, self.VAL_NAME, 0, self.orig_type, self.orig_val)
        else:
            try:
                with winreg.OpenKey(winreg.HKEY_CURRENT_USER, self.KEY_PATH, 0, winreg.KEY_SET_VALUE) as k:
                    try:
                        winreg.DeleteValue(k, self.VAL_NAME)
                    except FileNotFoundError:
                        pass
            except FileNotFoundError:
                pass
            if not self.key_existed:
                try:
                    winreg.DeleteKey(winreg.HKEY_CURRENT_USER, self.KEY_PATH)
                except OSError:
                    pass


def read_lang_reg() -> str | None:
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, LangRegGuard.KEY_PATH, 0, winreg.KEY_READ) as k:
            val, _ = winreg.QueryValueEx(k, LangRegGuard.VAL_NAME)
            return str(val)
    except FileNotFoundError:
        return None


# ---------------- Runner / Helpers ----------------

class Harness:
    def __init__(self, exe_path: Path, only_filters: list[str] | None, perf_secs: float) -> None:
        self.src_exe = exe_path.resolve()
        self.only_filters = [f.strip().upper() for f in only_filters if f.strip()] if only_filters else None
        self.perf_secs = perf_secs
        self.results: dict[str, dict] = {}
        self._fake_cache_dir = Path(tempfile.mkdtemp(prefix="perch-parity-fakes-"))
        self._fake_bins: dict[str, Path] = {}

    def close(self) -> None:
        shutil.rmtree(self._fake_cache_dir, ignore_errors=True)

    def want(self, check_id: str) -> bool:
        if not self.only_filters:
            return True
        cid = check_id.upper()
        for f in self.only_filters:
            if cid == f or cid.startswith(f + ".") or (len(f) == 1 and cid.startswith(f)):
                return True
        return False

    def want_group(self, prefix: str) -> bool:
        if not self.only_filters:
            return True
        p = prefix.upper()
        for f in self.only_filters:
            if f == p or f.startswith(p + ".") or p.startswith(f + ".") or (len(f) == 1 and p.startswith(f)):
                return True
        return False

    def record(self, check_id: str, status: str, detail: str, ms: float) -> None:
        self.results[check_id] = {"status": status, "detail": detail, "ms": round(ms, 2)}
        if detail:
            print(f"{status} {check_id}: {detail}")
        else:
            print(f"{status} {check_id}")

    def run_check(self, check_id: str, fn) -> None:
        if not self.want(check_id):
            return
        t0 = time.perf_counter()
        try:
            msg = fn()
            dt = (time.perf_counter() - t0) * 1000.0
            self.record(check_id, "PASS", msg or "", dt)
        except SkipCheck as sk:
            dt = (time.perf_counter() - t0) * 1000.0
            self.record(check_id, "SKIP", str(sk), dt)
        except AssertionError as err:
            dt = (time.perf_counter() - t0) * 1000.0
            self.record(check_id, "FAIL", str(err), dt)
        except Exception as err:
            dt = (time.perf_counter() - t0) * 1000.0
            self.record(check_id, "FAIL", f"{type(err).__name__}: {err}", dt)

    def make_sandbox(self, subdir: str | None = None) -> tuple[Path, Path, dict[str, str]]:
        root = Path(tempfile.mkdtemp(prefix="perch-parity-"))
        exe_dir = root / subdir if subdir else root
        exe_dir.mkdir(parents=True, exist_ok=True)
        exe_copy = exe_dir / self.src_exe.name
        shutil.copy2(self.src_exe, exe_copy)
        home_dir = root / "home"
        local_dir = root / "local"
        home_dir.mkdir(parents=True, exist_ok=True)
        local_dir.mkdir(parents=True, exist_ok=True)
        env = os.environ.copy()
        env["PERCH_HOME"] = str(home_dir)
        env["LOCALAPPDATA"] = str(local_dir)
        env.pop("PERCH_PROBE", None)
        env.pop("PERCH_CWD", None)
        return root, exe_copy, env

    def run_exe(
        self,
        exe: Path,
        args: list[str],
        *,
        stdin_bytes: bytes | None = None,
        env: dict[str, str] | None = None,
        timeout: float = 10.0,
        capture: bool = True,
    ) -> subprocess.CompletedProcess[bytes]:
        return subprocess.run(
            [str(exe), *args],
            input=stdin_bytes if capture else None,
            stdout=subprocess.PIPE if capture else None,
            stderr=subprocess.PIPE if capture else None,
            env=env,
            cwd=str(exe.parent),
            timeout=timeout,
            creationflags=CREATE_NO_WINDOW,
        )

    def compile_fake(self, cs_name: str, out_exe_name: str) -> Path:
        if out_exe_name in self._fake_bins:
            return self._fake_bins[out_exe_name]
        windir = os.environ.get("WINDIR", r"C:\Windows")
        csc = Path(windir) / "Microsoft.NET" / "Framework64" / "v4.0.30319" / "csc.exe"
        if not csc.exists():
            raise RuntimeError(f"csc.exe not found at {csc}")
        src = FAKES_DIR / cs_name
        out_exe = self._fake_cache_dir / out_exe_name
        res = subprocess.run(
            [str(csc), "/nologo", f"/out:{out_exe}", str(src)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=30,
            creationflags=CREATE_NO_WINDOW,
        )
        if res.returncode != 0 or not out_exe.exists():
            raise RuntimeError(
                f"Failed to compile {cs_name}: rc={res.returncode} "
                f"{res.stdout.decode('utf-8', 'replace')} {res.stderr.decode('utf-8', 'replace')}"
            )
        self._fake_bins[out_exe_name] = out_exe
        return out_exe


class SkipCheck(Exception):
    pass


def read_text_real(path: Path) -> str:
    return path.read_text(encoding="utf-8-sig").replace("\r\n", "\n")


def parse_seen(path: Path) -> dict[str, str]:
    out: dict[str, str] = {}
    if not path.exists():
        return out
    for line in read_text_real(path).splitlines():
        line = line.strip()
        if "=" in line:
            k, v = line.split("=", 1)
            out[k.strip()] = v.strip()
    return out


def format_local_reset(unix_sec: float, include_day: bool) -> str:
    dt = datetime.datetime.fromtimestamp(int(unix_sec))
    if include_day:
        return f"{dt.day} {MONTHS_EN[dt.month - 1]} {dt.hour:02d}:{dt.minute:02d}"
    return f"{dt.hour:02d}:{dt.minute:02d}"


def measure_bar_fill(rows: list[list[tuple[int, int, int]]], bar_x: int, bar_y: int, width: int = 42) -> int:
    """Measure filled bar length in pixels starting at (bar_x, bar_y).

    Non-stale filled bars are green, amber, or red (chroma max-min > 18),
    whereas the empty track (and white flash over empty track) is neutral grey (chroma <= 5).
    """
    row = rows[bar_y]
    filled = 0
    for dx in range(width):
        r, g, b = row[bar_x + dx]
        chroma = max(r, g, b) - min(r, g, b)
        if chroma > 18:
            filled = dx + 1
    return filled


# ---------------- Section A1: --hook ----------------

def run_a1(h: Harness) -> None:
    if not h.want_group("A1"):
        return
    root, exe, env = h.make_sandbox()
    try:
        state_dir = exe.parent / "state"

        def hook_call(payload: bytes | str, extra_env: dict[str, str] | None = None) -> subprocess.CompletedProcess[bytes]:
            e = env.copy()
            if extra_env:
                e.update(extra_env)
            data = payload.encode("utf-8") if isinstance(payload, str) else payload
            return h.run_exe(exe, ["--hook"], stdin_bytes=data, env=e, timeout=10.0)

        def assert_state(sid: str, exp_state: str, exp_detail: str, now_ts: float) -> None:
            f = state_dir / f"{sid}.txt"
            assert f.exists(), f"missing state file {f.name}"
            raw = read_text_real(f).strip()
            parts = raw.split("|")
            assert len(parts) in (3, 4), f"expected 3 or 4 pipe fields, got {raw!r}"
            assert parts[0] == exp_state, f"expected state {exp_state!r} got {parts[0]!r}"
            assert parts[1] == exp_detail, f"expected detail {exp_detail!r} got {parts[1]!r}"
            ts = int(parts[2])
            assert abs(ts - now_ts) <= 2, f"timestamp {ts} not within ±2s of {int(now_ts)}"
            if len(parts) == 4:
                hwnd = int(parts[3])
                assert hwnd >= 0, f"expected hwnd >= 0, got {hwnd}"

        def test_missing_dir() -> None:
            if state_dir.exists():
                shutil.rmtree(state_dir)
            t = time.time()
            r = hook_call(json.dumps({"hook_event_name": "UserPromptSubmit", "session_id": "s_init"}))
            assert r.returncode == 0, f"exit {r.returncode}"
            assert state_dir.is_dir(), "state dir not created"
            assert_state("s_init", "think", "", t)

        h.run_check("A1.missing_state_dir", test_missing_dir)

        def test_user_prompt() -> None:
            t = time.time()
            r = hook_call(json.dumps({"hook_event_name": "UserPromptSubmit", "session_id": "s1"}))
            assert r.returncode == 0, f"exit {r.returncode}"
            assert_state("s1", "think", "", t)

        h.run_check("A1.think_user_prompt", test_user_prompt)

        def test_post_tool() -> None:
            t = time.time()
            r = hook_call(json.dumps({"hook_event_name": "PostToolUse", "session_id": "s2"}))
            assert r.returncode == 0, f"exit {r.returncode}"
            assert_state("s2", "think", "", t)

        h.run_check("A1.think_post_tool", test_post_tool)

        def test_pre_tool() -> None:
            t = time.time()
            r = hook_call(json.dumps({"hook_event_name": "PreToolUse", "session_id": "s3", "tool_name": "Edit"}))
            assert r.returncode == 0, f"exit {r.returncode}"
            assert_state("s3", "tool", "Edit", t)

        h.run_check("A1.tool", test_pre_tool)

        def test_perm_req() -> None:
            t = time.time()
            r = hook_call(json.dumps({"hook_event_name": "PermissionRequest", "session_id": "s4"}))
            assert r.returncode == 0, f"exit {r.returncode}"
            assert_state("s4", "wait", "", t)

        h.run_check("A1.wait_permission_req", test_perm_req)

        def test_notif_perm() -> None:
            t = time.time()
            r = hook_call(json.dumps({"hook_event_name": "Notification", "session_id": "s5", "message": "Claude needs Permission to run"}))
            assert r.returncode == 0, f"exit {r.returncode}"
            assert_state("s5", "wait", "", t)

        h.run_check("A1.wait_notif_permission", test_notif_perm)

        def test_notif_perm_upper() -> None:
            t = time.time()
            r = hook_call(json.dumps({"hook_event_name": "Notification", "session_id": "s5_up", "message": "PERMISSION REQUIRED"}))
            assert r.returncode == 0, f"exit {r.returncode}"
            assert_state("s5_up", "wait", "", t)

        h.run_check("A1.wait_notif_permission_upper", test_notif_perm_upper)

        def test_notif_other() -> None:
            f = state_dir / "s6.txt"
            if f.exists():
                f.unlink()
            r = hook_call(json.dumps({"hook_event_name": "Notification", "session_id": "s6", "message": "Task finished"}))
            assert r.returncode == 0, f"exit {r.returncode}"
            assert not f.exists(), "unexpected state file for non-permission notification"

        h.run_check("A1.notif_other_ignored", test_notif_other)

        def test_stop() -> None:
            t = time.time()
            r = hook_call(json.dumps({"hook_event_name": "Stop", "session_id": "s7"}))
            assert r.returncode == 0, f"exit {r.returncode}"
            assert_state("s7", "done", "", t)

        h.run_check("A1.done", test_stop)

        def test_session_end() -> None:
            f = state_dir / "s8.txt"
            state_dir.mkdir(exist_ok=True)
            f.write_text("think||1700000000", encoding="utf-8")
            r = hook_call(json.dumps({"hook_event_name": "SessionEnd", "session_id": "s8"}))
            assert r.returncode == 0, f"exit {r.returncode}"
            assert not f.exists(), "SessionEnd did not delete state file"

        h.run_check("A1.session_end", test_session_end)

        def test_sanitize() -> None:
            t = time.time()
            r = hook_call(json.dumps({"hook_event_name": "UserPromptSubmit", "session_id": "ab/../c d"}))
            assert r.returncode == 0, f"exit {r.returncode}"
            assert_state("abcd", "think", "", t)
            r2 = hook_call(json.dumps({"hook_event_name": "UserPromptSubmit", "session_id": "x_1-Z/!@#"}))
            assert r2.returncode == 0, f"exit {r2.returncode}"
            assert_state("x_1-Z", "think", "", time.time())

        h.run_check("A1.sanitize_id", test_sanitize)

        def test_empty_id() -> None:
            before = set(p.name for p in state_dir.glob("*")) if state_dir.exists() else set()
            for sid in ("", "../!@ ", "   "):
                r = hook_call(json.dumps({"hook_event_name": "UserPromptSubmit", "session_id": sid}))
                assert r.returncode == 0, f"exit {r.returncode}"
            after = set(p.name for p in state_dir.glob("*")) if state_dir.exists() else set()
            assert before == after, f"unexpected files created: {after - before}"

        h.run_check("A1.empty_id", test_empty_id)

        def test_unknown_and_bad() -> None:
            before = set(p.name for p in state_dir.glob("*")) if state_dir.exists() else set()
            for raw in (
                json.dumps({"hook_event_name": "OtherEvent", "session_id": "s_other"}),
                "{malformed json",
                "",
            ):
                r = hook_call(raw)
                assert r.returncode == 0, f"exit {r.returncode}"
            after = set(p.name for p in state_dir.glob("*")) if state_dir.exists() else set()
            assert before == after, f"unexpected files created: {after - before}"

        h.run_check("A1.malformed_empty_unknown", test_unknown_and_bad)

        def test_perch_probe() -> None:
            f = state_dir / "s_probe.txt"
            if f.exists():
                f.unlink()
            r = hook_call(
                json.dumps({"hook_event_name": "PreToolUse", "session_id": "s_probe", "tool_name": "Bash"}),
                extra_env={"PERCH_PROBE": "1"},
            )
            assert r.returncode == 0, f"exit {r.returncode}"
            assert not f.exists(), "PERCH_PROBE=1 should not write state file"

        h.run_check("A1.perch_probe_ignored", test_perch_probe)
    finally:
        shutil.rmtree(root, ignore_errors=True)


# ---------------- Section A2: --status ----------------

def run_a2(h: Harness) -> None:
    if not h.want_group("A2"):
        return
    root, exe, env = h.make_sandbox()
    usage_path = exe.parent / "usage.json"
    try:
        with LangRegGuard():
            # Ensure English for non-Turkish tests
            h.run_exe(exe, ["--lang", "en"], env=env)

            def test_normal_en() -> None:
                if usage_path.exists():
                    usage_path.unlink()
                t_now = int(time.time())
                r5 = t_now + 7200
                r7 = t_now + 3 * 86400 + 3600
                payload = json.dumps({
                    "rate_limits": {
                        "five_hour": {"used_percentage": 20, "resets_at": r5},
                        "seven_day": {"used_percentage": 35, "resets_at": r7},
                    }
                }).encode("utf-8")
                r = h.run_exe(exe, ["--status"], stdin_bytes=payload, env=env)
                assert r.returncode == 0, f"exit {r.returncode}"
                assert usage_path.exists(), "usage.json not created"
                raw_bytes = usage_path.read_bytes()
                assert not raw_bytes.startswith(b"\xef\xbb\xbf"), "usage.json should not have UTF-8 BOM"
                text = raw_bytes.decode("utf-8")
                obj = json.loads(text)
                at = obj["at"]
                assert abs(at - t_now) <= 2, f"at={at} not within ±2s of {t_now}"
                exp_r5 = format_local_reset(r5, False)
                exp_r7 = format_local_reset(r7, True)
                expected_json = (
                    f'{{"session": {{"used": 20, "reset": "{exp_r5}"}}, '
                    f'"week": {{"used": 35, "reset": "{exp_r7}"}}, '
                    f'"at": {at}, "src": "statusline"}}'
                )
                assert text == expected_json, f"exact usage.json mismatch:\n  expected: {expected_json}\n  got:      {text}"
                exp_out = "✻ 5h 80%  ·  wk 65% left".encode("utf-8")
                assert r.stdout == exp_out, f"stdout expected {exp_out!r} got {r.stdout!r}"

            h.run_check("A2.normal_en", test_normal_en)

            def test_round() -> None:
                t_now = int(time.time())
                payload = json.dumps({
                    "rate_limits": {
                        "five_hour": {"used_percentage": 12.5, "resets_at": t_now + 3600},
                        "seven_day": {"used_percentage": 12.4, "resets_at": t_now + 86400},
                    }
                }).encode("utf-8")
                r = h.run_exe(exe, ["--status"], stdin_bytes=payload, env=env)
                assert r.returncode == 0, f"exit {r.returncode}"
                obj = json.loads(read_text_real(usage_path))
                got_s = obj["session"]["used"]
                got_w = obj["week"]["used"]
                assert got_s == 13, f"expected 13 got {got_s}"
                assert got_w == 12, f"expected 12 got {got_w}"

            h.run_check("A2.round", test_round)

            def test_ms_vs_s() -> None:
                t_now = int(time.time())
                r5_sec = t_now + 5400
                r7_sec = t_now + 2 * 86400
                payload = json.dumps({
                    "rate_limits": {
                        "five_hour": {"used_percentage": 10, "resets_at": r5_sec * 1000},
                        "seven_day": {"used_percentage": 25, "resets_at": r7_sec * 1000},
                    }
                }).encode("utf-8")
                r = h.run_exe(exe, ["--status"], stdin_bytes=payload, env=env)
                assert r.returncode == 0, f"exit {r.returncode}"
                obj = json.loads(read_text_real(usage_path))
                assert obj["session"]["reset"] == format_local_reset(r5_sec, False), (
                    f"5h ms reset expected {format_local_reset(r5_sec, False)!r} got {obj['session']['reset']!r}"
                )
                assert obj["week"]["reset"] == format_local_reset(r7_sec, True), (
                    f"7d ms reset expected {format_local_reset(r7_sec, True)!r} got {obj['week']['reset']!r}"
                )

            h.run_check("A2.ms_timestamps", test_ms_vs_s)

            def test_null_resets() -> None:
                payload = json.dumps({
                    "rate_limits": {
                        "five_hour": {"used_percentage": 5, "resets_at": None},
                        "seven_day": {"used_percentage": 8},
                    }
                }).encode("utf-8")
                r = h.run_exe(exe, ["--status"], stdin_bytes=payload, env=env)
                assert r.returncode == 0, f"exit {r.returncode}"
                obj = json.loads(read_text_real(usage_path))
                assert obj["session"]["reset"] == "", f"expected '' got {obj['session']['reset']!r}"
                assert obj["week"]["reset"] == "", f"expected '' got {obj['week']['reset']!r}"

            h.run_check("A2.null_resets", test_null_resets)

            def test_missing_blocks() -> None:
                cases = [
                    b"{}",
                    json.dumps({"rate_limits": {"five_hour": {"used_percentage": 10}}}).encode("utf-8"),
                    json.dumps({"rate_limits": {"seven_day": {"used_percentage": 10}}}).encode("utf-8"),
                    b"{not json",
                    b"",
                ]
                for c in cases:
                    if usage_path.exists():
                        usage_path.unlink()
                    r = h.run_exe(exe, ["--status"], stdin_bytes=c, env=env)
                    assert r.returncode == 0, f"exit {r.returncode}"
                    assert not usage_path.exists(), f"usage.json should not be written for {c!r}"
                    assert r.stdout == b"", f"expected empty stdout, got {r.stdout!r}"

            h.run_check("A2.missing_blocks", test_missing_blocks)

            def test_bom_and_crlf() -> None:
                if usage_path.exists():
                    usage_path.unlink()
                t_now = int(time.time())
                body = (
                    '{\r\n  "rate_limits": {\r\n'
                    f'    "five_hour": {{"used_percentage": 16, "resets_at": {t_now + 3600}}},\r\n'
                    f'    "seven_day": {{"used_percentage": 40, "resets_at": {t_now + 86400}}}\r\n'
                    '  }\r\n}\r\n'
                )
                r = h.run_exe(exe, ["--status"], stdin_bytes=b"\xef\xbb\xbf" + body.encode("utf-8"), env=env)
                assert r.returncode == 0, f"exit {r.returncode}"
                assert usage_path.exists(), "BOM input should write usage.json"
                exp_out = "✻ 5h 84%  ·  wk 60% left".encode("utf-8")
                assert r.stdout == exp_out, f"stdout expected {exp_out!r} got {r.stdout!r}"

            h.run_check("A2.bom_input", test_bom_and_crlf)

            def test_replace_not_append() -> None:
                usage_path.write_text("Z" * 600, encoding="utf-8")
                payload = json.dumps({
                    "rate_limits": {
                        "five_hour": {"used_percentage": 1, "resets_at": None},
                        "seven_day": {"used_percentage": 2, "resets_at": None},
                    }
                }).encode("utf-8")
                r = h.run_exe(exe, ["--status"], stdin_bytes=payload, env=env)
                assert r.returncode == 0, f"exit {r.returncode}"
                text = usage_path.read_text(encoding="utf-8")
                assert "Z" not in text, "old usage.json content remained"
                obj = json.loads(text)
                assert obj["session"]["used"] == 1 and obj["week"]["used"] == 2

            h.run_check("A2.replace_existing", test_replace_not_append)

            def test_tr_stdout() -> None:
                h.run_exe(exe, ["--lang", "tr"], env=env)
                payload = json.dumps({
                    "rate_limits": {
                        "five_hour": {"used_percentage": 16, "resets_at": None},
                        "seven_day": {"used_percentage": 40, "resets_at": None},
                    }
                }).encode("utf-8")
                r = h.run_exe(exe, ["--status"], stdin_bytes=payload, env=env)
                assert r.returncode == 0, f"exit {r.returncode}"
                exp_out = "✻ 5s %84  ·  hf %60 kaldı".encode("utf-8")
                assert r.stdout == exp_out, f"tr stdout expected {exp_out!r} got {r.stdout!r}"

            h.run_check("A2.turkish_stdout", test_tr_stdout)
    finally:
        shutil.rmtree(root, ignore_errors=True)


# ---------------- Section A3: --probe go ----------------

def _write_sqlite_rows(db_path: Path, rows: list[tuple[str, dict]]) -> None:
    db_path.parent.mkdir(parents=True, exist_ok=True)
    if db_path.exists():
        db_path.unlink()
    con = sqlite3.connect(str(db_path))
    try:
        con.execute("CREATE TABLE message(id TEXT PRIMARY KEY, data TEXT)")
        con.executemany(
            "INSERT INTO message(id, data) VALUES (?, ?)",
            [(rid, json.dumps(data)) for rid, data in rows],
        )
        con.commit()
    finally:
        con.close()


def _expected_go_calc(all_rows: list[tuple[str, dict]], now_ts: float) -> dict:
    # Deduplicate by id preserving insertion order, filter provider/cost/time/future
    seen: set[str] = set()
    items: list[tuple[float, float, str]] = []
    for rid, d in all_rows:
        if rid in seen:
            continue
        seen.add(rid)
        if d.get("providerID") != "opencode-go":
            continue
        cost = d.get("cost")
        if cost is None or isinstance(cost, bool) or not isinstance(cost, (int, float)):
            continue
        t_obj = d.get("time")
        if not isinstance(t_obj, dict):
            continue
        created = t_obj.get("created")
        if created is None or isinstance(created, bool) or not isinstance(created, (int, float)):
            continue
        ts = float(created)
        if ts > 1e11:
            ts /= 1000.0
        if ts > now_ts:
            continue
        model = d.get("modelID")
        items.append((ts, float(cost), model if isinstance(model, str) else "?"))

    items.sort(key=lambda x: x[0])

    limit5, limitw, limitm = 12.0, 30.0, 60.0
    if not items:
        five = {"percent": 100.0, "spend": 0.0, "limit": limit5, "resets_at": None, "active": False}
    else:
        start = items[0][0]
        for ts, _, _ in items:
            if ts >= start + 18000.0:
                start = ts
        if now_ts >= start + 18000.0:
            five = {"percent": 100.0, "spend": 0.0, "limit": limit5, "resets_at": None, "active": False}
        else:
            sp = sum(c for ts, c, _ in items if start <= ts < start + 18000.0)
            five = {
                "percent": max(0.0, 1.0 - sp / limit5) * 100.0,
                "spend": sp,
                "limit": limit5,
                "resets_at": start + 18000.0,
                "active": True,
            }

    utc_now = datetime.datetime.now(datetime.timezone.utc)
    week_start_dt = datetime.datetime(utc_now.year, utc_now.month, utc_now.day, tzinfo=datetime.timezone.utc) - datetime.timedelta(
        days=utc_now.weekday()
    )
    ws = week_start_dt.timestamp()
    we = (week_start_dt + datetime.timedelta(days=7)).timestamp()
    week_spend = sum(c for ts, c, _ in items if ws <= ts < we)
    week = {"percent": max(0.0, 1.0 - week_spend / limitw) * 100.0, "spend": week_spend, "limit": limitw, "resets_at": we}

    local_now = datetime.datetime.now()
    ms = datetime.datetime(local_now.year, local_now.month, 1).timestamp()
    month_spend = sum(c for ts, c, _ in items if ts >= ms)
    month = {"spend": month_spend, "limit": limitm}

    per_model: dict[str, float] = {}
    for ts, c, m in items:
        if ws <= ts < we:
            per_model[m] = per_model.get(m, 0.0) + c
    top3 = sorted(per_model.items(), key=lambda kv: kv[1], reverse=True)[:3]
    models = [{"model": m, "cost": c} for m, c in top3]
    return {"five_hour": five, "week": week, "month": month, "models": models}


def run_a3(h: Harness) -> None:
    if not h.want_group("A3"):
        return

    def test_active() -> None:
        root, exe, env = h.make_sandbox()
        try:
            home = root / "home"
            db1 = home / ".local" / "share" / "opencode" / "opencode.db"
            db2 = home / ".opencode-cli" / "opencode" / "opencode.db"
            out_json = root / "go_active.json"

            now_ts = int(time.time())
            utc_now = datetime.datetime.now(datetime.timezone.utc)
            week_start_dt = datetime.datetime(utc_now.year, utc_now.month, utc_now.day, tzinfo=datetime.timezone.utc) - datetime.timedelta(
                days=utc_now.weekday()
            )
            last_week_ts = int(week_start_dt.timestamp()) - 3600

            rows_db1 = [
                # Prior 5h window (7h ago) -> triggers new window logic
                ("m_old_win", {"providerID": "opencode-go", "cost": 0.40, "modelID": "model-a", "time": {"created": now_ts - 7 * 3600}}),
                # New 5h window start (~1h ago, seconds)
                ("m_win_start", {"providerID": "opencode-go", "cost": 1.50, "modelID": "model-a", "time": {"created": now_ts - 3600}}),
                # In-window row with ms timestamp
                ("m_win_ms", {"providerID": "opencode-go", "cost": 2.25, "modelID": "model-b", "time": {"created": (now_ts - 1800) * 1000}}),
                # Duplicate across both DBs
                ("m_dup", {"providerID": "opencode-go", "cost": 0.75, "modelID": "model-c", "time": {"created": now_ts - 900}}),
                # Missing modelID -> "?"
                ("m_nomodel", {"providerID": "opencode-go", "cost": 0.90, "time": {"created": now_ts - 700}}),
                # Last week row (excluded from week, included in month if same month)
                ("m_last_wk", {"providerID": "opencode-go", "cost": 3.50, "modelID": "model-old", "time": {"created": last_week_ts}}),
                # Future row -> ignored
                ("m_future", {"providerID": "opencode-go", "cost": 9.99, "modelID": "model-f", "time": {"created": now_ts + 3600}}),
                # Other provider -> ignored
                ("m_other", {"providerID": "anthropic", "cost": 5.00, "modelID": "claude", "time": {"created": now_ts - 1200}}),
                # Missing cost -> ignored
                ("m_nocost", {"providerID": "opencode-go", "modelID": "model-x", "time": {"created": now_ts - 1100}}),
            ]
            rows_db2 = [
                # Same id as db1 -> must be deduplicated
                ("m_dup", {"providerID": "opencode-go", "cost": 0.75, "modelID": "model-c", "time": {"created": now_ts - 900}}),
                # 4th+ model only in second DB
                ("m_db2_only", {"providerID": "opencode-go", "cost": 0.30, "modelID": "model-d", "time": {"created": now_ts - 500}}),
            ]
            _write_sqlite_rows(db1, rows_db1)
            _write_sqlite_rows(db2, rows_db2)

            r = h.run_exe(exe, ["--probe", "go", str(out_json)], env=env, timeout=10.0)
            assert r.returncode == 0, f"expected exit 0 got {r.returncode}"
            got = json.loads(read_text_real(out_json))
            assert abs(got["updated"] - time.time()) <= 3, f"updated={got['updated']} out of range"
            go = got["go"]
            assert go["ok"] is True and go["error"] is None, f"go not ok: {go}"
            data = go["data"]

            exp = _expected_go_calc(rows_db2 + rows_db1, time.time())
            fh, efh = data["five_hour"], exp["five_hour"]
            assert fh["active"] is True, f"expected active=True got {fh}"
            assert abs(fh["spend"] - efh["spend"]) < 1e-6, f"5h spend exp {efh['spend']} got {fh['spend']}"
            assert abs(fh["percent"] - efh["percent"]) < 1e-6, f"5h pct exp {efh['percent']} got {fh['percent']}"
            assert fh["limit"] == 12, f"5h limit {fh['limit']}"
            assert abs(fh["resets_at"] - efh["resets_at"]) <= 2, f"5h resets_at exp {efh['resets_at']} got {fh['resets_at']}"

            wk, ewk = data["week"], exp["week"]
            assert abs(wk["spend"] - ewk["spend"]) < 1e-6, f"week spend exp {ewk['spend']} got {wk['spend']}"
            assert abs(wk["percent"] - ewk["percent"]) < 1e-6, f"week pct exp {ewk['percent']} got {wk['percent']}"
            assert wk["limit"] == 30
            assert abs(wk["resets_at"] - ewk["resets_at"]) <= 2

            mo, emo = data["month"], exp["month"]
            assert abs(mo["spend"] - emo["spend"]) < 1e-6, f"month spend exp {emo['spend']} got {mo['spend']}"
            assert mo["limit"] == 60

            mods, emods = data["models"], exp["models"]
            assert len(mods) == 3, f"expected top 3 models, got {len(mods)}: {mods}"
            for i in range(3):
                assert mods[i]["model"] == emods[i]["model"], f"model[{i}] exp {emods[i]['model']} got {mods[i]['model']}"
                assert abs(mods[i]["cost"] - emods[i]["cost"]) < 1e-6, f"model[{i}] cost exp {emods[i]['cost']} got {mods[i]['cost']}"
        finally:
            shutil.rmtree(root, ignore_errors=True)

    h.run_check("A3.active_and_merge", test_active)

    def test_inactive() -> None:
        root, exe, env = h.make_sandbox()
        try:
            db1 = root / "home" / ".local" / "share" / "opencode" / "opencode.db"
            out_json = root / "go_inactive.json"
            now_ts = int(time.time())
            _write_sqlite_rows(
                db1,
                [("m_stale", {"providerID": "opencode-go", "cost": 2.0, "modelID": "model-a", "time": {"created": now_ts - 6 * 3600}})],
            )
            r = h.run_exe(exe, ["--probe", "go", str(out_json)], env=env, timeout=10.0)
            assert r.returncode == 0, f"exit {r.returncode}"
            got = json.loads(read_text_real(out_json))
            fh = got["go"]["data"]["five_hour"]
            assert fh["active"] is False and fh["spend"] == 0 and fh["percent"] == 100 and fh["resets_at"] is None and fh["limit"] == 12, (
                f"unexpected inactive five_hour: {fh}"
            )
        finally:
            shutil.rmtree(root, ignore_errors=True)

    h.run_check("A3.inactive_window", test_inactive)

    def test_no_db() -> None:
        root, exe, env = h.make_sandbox()
        try:
            out_json = root / "go_nodb.json"
            r = h.run_exe(exe, ["--probe", "go", str(out_json)], env=env, timeout=10.0)
            assert r.returncode == 1, f"expected exit 1 got {r.returncode}"
            got = json.loads(read_text_real(out_json))
            go = got["go"]
            assert go["ok"] is False and go["data"] is None and bool(go["error"]), f"unexpected no-db output: {go}"
        finally:
            shutil.rmtree(root, ignore_errors=True)

    h.run_check("A3.no_db", test_no_db)

    def test_no_table() -> None:
        root, exe, env = h.make_sandbox()
        try:
            db1 = root / "home" / ".local" / "share" / "opencode" / "opencode.db"
            db1.parent.mkdir(parents=True, exist_ok=True)
            con = sqlite3.connect(str(db1))
            try:
                con.execute("CREATE TABLE other(x INT)")
                con.commit()
            finally:
                con.close()
            out_json = root / "go_notable.json"
            r = h.run_exe(exe, ["--probe", "go", str(out_json)], env=env, timeout=10.0)
            assert r.returncode == 0, f"expected exit 0 got {r.returncode}"
            got = json.loads(read_text_real(out_json))
            go = got["go"]
            assert go["ok"] is True and go["data"]["five_hour"]["spend"] == 0 and go["data"]["week"]["spend"] == 0, f"unexpected: {go}"
        finally:
            shutil.rmtree(root, ignore_errors=True)

    h.run_check("A3.no_message_table", test_no_table)


# ---------------- Section A4: --probe claude ----------------

def run_a4(h: Harness) -> None:
    if not h.want_group("A4"):
        return

    def setup_claude(root: Path, cfg: dict[str, str]) -> tuple[Path, Path]:
        fake_bin = h.compile_fake("FakeClaude.cs", "FakeClaude.exe")
        dst = root / "home" / ".local" / "bin" / "claude.exe"
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(fake_bin, dst)
        (dst.parent / "fake.json").write_text(json.dumps(cfg), encoding="utf-8")
        return dst, dst.parent / "seen.txt"

    def test_normal() -> None:
        root, exe, env = h.make_sandbox(subdir="app")
        try:
            fake_exe, seen_path = setup_claude(root, {"mode": "normal", "screen_file": str(FIXTURES_DIR / "claude-usage.txt")})
            out_json = root / "claude_out.json"
            r = h.run_exe(exe, ["--probe", "claude", str(out_json)], env=env, timeout=60.0, capture=False)
            assert r.returncode == 0, f"expected exit 0 got {r.returncode}"
            obj = json.loads(read_text_real(out_json))
            assert "src" not in obj, f"probe output must not contain 'src': {obj}"
            assert obj["session"] == {"used": 15, "reset": "15:30"}, f"session got {obj.get('session')}"
            assert obj["week"] == {"used": 33, "reset": "8 Dec 01:00"}, f"week got {obj.get('week')}"
            assert abs(obj["at"] - time.time()) <= 5, f"at out of range: {obj.get('at')}"

            seen = parse_seen(seen_path)
            assert seen.get("PERCH_PROBE") == "1", f"PERCH_PROBE={seen.get('PERCH_PROBE')!r}"
            assert seen.get("CLAUDE_CODE_CHILD_SESSION") == "1", f"CLAUDE_CODE_CHILD_SESSION={seen.get('CLAUDE_CODE_CHILD_SESSION')!r}"
            exp_cwd = os.path.normcase(str(exe.parent.parent.resolve()))
            got_cwd = os.path.normcase(os.path.abspath(seen.get("CWD", "")))
            assert got_cwd == exp_cwd, f"cwd expected {exp_cwd} got {got_cwd}"
            cols = int(seen.get("COLS", "0"))
            rows = int(seen.get("ROWS", "0"))
            assert (cols, rows) == (140, 50), f"console size expected 140x50 got {cols}x{rows}"

            time.sleep(0.2)
            leftovers = any_process_matching_path(fake_exe)
            assert not leftovers, f"leftover FakeClaude process(es): {leftovers}"
        finally:
            shutil.rmtree(root, ignore_errors=True)

    h.run_check("A4.normal", test_normal)

    def test_midnight_and_no_reset() -> None:
        root, exe, env = h.make_sandbox(subdir="app")
        try:
            screen = (
                " Current session\n"
                " ██████████                                         42% used\n"
                " Resets 12am (Europe/Istanbul)\n\n"
                " Current week (all models)\n"
                " ███                                                7% used\n"
            )
            scr_file = root / "screen_12am.txt"
            scr_file.write_text(screen, encoding="utf-8")
            fake_exe, _ = setup_claude(root, {"mode": "normal", "screen_file": str(scr_file)})
            out_json = root / "claude_12am.json"
            r = h.run_exe(exe, ["--probe", "claude", str(out_json)], env=env, timeout=60.0, capture=False)
            assert r.returncode == 0, f"exit {r.returncode}"
            obj = json.loads(read_text_real(out_json))
            assert obj["session"] == {"used": 42, "reset": "00:00"}, f"session got {obj.get('session')}"
            assert obj["week"] == {"used": 7, "reset": ""}, f"week got {obj.get('week')}"
            time.sleep(0.2)
            assert not any_process_matching_path(fake_exe), "leftover FakeClaude process"
        finally:
            shutil.rmtree(root, ignore_errors=True)

    h.run_check("A4.12am_and_no_reset", test_midnight_and_no_reset)

    def test_missing() -> None:
        root, exe, env = h.make_sandbox(subdir="app")
        try:
            out_json = root / "claude_missing.json"
            t0 = time.perf_counter()
            r = h.run_exe(exe, ["--probe", "claude", str(out_json)], env=env, timeout=15.0, capture=False)
            dt = time.perf_counter() - t0
            assert r.returncode == 1, f"expected exit 1 got {r.returncode}"
            assert dt < 5.0, f"missing claude took too long: {dt:.2f}s"
            assert read_text_real(out_json).strip() == "{}", f"expected '{{}}' got {read_text_real(out_json)!r}"
        finally:
            shutil.rmtree(root, ignore_errors=True)

    h.run_check("A4.missing", test_missing)

    def test_timeout() -> None:
        root, exe, env = h.make_sandbox(subdir="app")
        try:
            fake_exe, _ = setup_claude(root, {"mode": "hang"})
            out_json = root / "claude_timeout.json"
            t0 = time.perf_counter()
            r = h.run_exe(exe, ["--probe", "claude", str(out_json)], env=env, timeout=60.0, capture=False)
            dt = time.perf_counter() - t0
            assert r.returncode == 1, f"expected exit 1 got {r.returncode}"
            assert dt <= 45.0, f"timeout took {dt:.2f}s (> 45s)"
            assert read_text_real(out_json).strip() == "{}", f"expected '{{}}' got {read_text_real(out_json)!r}"
            time.sleep(0.2)
            assert not any_process_matching_path(fake_exe), "leftover FakeClaude process after timeout"
        finally:
            shutil.rmtree(root, ignore_errors=True)

    h.run_check("A4.timeout", test_timeout)


# ---------------- Section A5: --probe agy ----------------

def run_a5(h: Harness) -> None:
    if not h.want_group("A5"):
        return

    def setup_agy(root: Path, cfg: dict[str, str]) -> tuple[Path, Path]:
        fake_bin = h.compile_fake("FakeAgy.cs", "FakeAgy.exe")
        dst = root / "local" / "agy" / "bin" / "agy.exe"
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(fake_bin, dst)
        (dst.parent / "fake.json").write_text(json.dumps(cfg), encoding="utf-8")
        return dst, dst.parent / "seen.txt"

    def test_normal() -> None:
        root, exe, env = h.make_sandbox()
        try:
            fake_exe, seen_path = setup_agy(root, {"mode": "normal", "screen_file": str(FIXTURES_DIR / "agy-usage.txt")})
            out_json = root / "agy_out.json"
            r = h.run_exe(exe, ["--probe", "agy", str(out_json)], env=env, timeout=40.0, capture=False)
            now_after = time.time()
            assert r.returncode == 0, f"expected exit 0 got {r.returncode}"
            got = json.loads(read_text_real(out_json))
            assert abs(got["updated"] - now_after) <= 5, f"updated out of range: {got['updated']}"
            agy = got["agy"]
            assert agy["ok"] is True and agy["error"] is None, f"agy not ok: {agy}"
            groups = agy["groups"]
            assert [g["group"] for g in groups] == ["GEMINI MODELS", "CLAUDE AND GPT MODELS"], f"groups: {groups}"

            g0, g1 = groups[0], groups[1]
            assert abs(g0["weekly"]["percent"] - 87.5) < 1e-6, f"g0 weekly pct {g0['weekly']}"
            exp_g0_wk = now_after + (2 * 86400 + 3 * 3600 + 10 * 60)
            assert abs(g0["weekly"]["resets_at"] - exp_g0_wk) <= 3.0, f"g0 weekly resets_at delta {g0['weekly']['resets_at'] - exp_g0_wk:.2f}s"

            assert abs(g0["five_hour"]["percent"] - 62.0) < 1e-6, f"g0 5h pct {g0['five_hour']}"
            exp_g0_5h = now_after + (4 * 3600 + 5 * 60)
            assert abs(g0["five_hour"]["resets_at"] - exp_g0_5h) <= 3.0, f"g0 5h resets_at delta {g0['five_hour']['resets_at'] - exp_g0_5h:.2f}s"

            assert abs(g1["weekly"]["percent"] - 100.0) < 1e-6, f"g1 weekly pct {g1['weekly']}"
            assert g1["weekly"]["resets_at"] is None, f"expected null resets_at when Refreshes missing, got {g1['weekly']}"

            assert abs(g1["five_hour"]["percent"] - 75.25) < 1e-6, f"g1 5h pct {g1['five_hour']}"
            exp_g1_5h = now_after + (1 * 3600 + 20 * 60)
            assert abs(g1["five_hour"]["resets_at"] - exp_g1_5h) <= 3.0, f"g1 5h resets_at delta {g1['five_hour']['resets_at'] - exp_g1_5h:.2f}s"

            seen = parse_seen(seen_path)
            exp_cwd = os.path.normcase(str((root / "home").resolve()))
            got_cwd = os.path.normcase(os.path.abspath(seen.get("CWD", "")))
            assert got_cwd == exp_cwd, f"agy cwd expected {exp_cwd} got {got_cwd}"
            cols, rows = int(seen.get("COLS", "0")), int(seen.get("ROWS", "0"))
            assert (cols, rows) == (160, 50), f"agy console size expected 160x50 got {cols}x{rows}"

            time.sleep(0.2)
            assert not any_process_matching_path(fake_exe), "leftover FakeAgy process"
        finally:
            shutil.rmtree(root, ignore_errors=True)

    h.run_check("A5.normal", test_normal)

    def test_missing() -> None:
        root, exe, env = h.make_sandbox()
        try:
            out_json = root / "agy_missing.json"
            t0 = time.perf_counter()
            r = h.run_exe(exe, ["--probe", "agy", str(out_json)], env=env, timeout=15.0, capture=False)
            dt = time.perf_counter() - t0
            assert r.returncode == 1, f"expected exit 1 got {r.returncode}"
            assert dt < 5.0, f"missing agy took too long: {dt:.2f}s"
            got = json.loads(read_text_real(out_json))
            assert got["agy"]["ok"] is False and got["agy"]["error"] == "agy_missing", f"got {got}"
        finally:
            shutil.rmtree(root, ignore_errors=True)

    h.run_check("A5.missing", test_missing)

    def test_timeout() -> None:
        root, exe, env = h.make_sandbox()
        try:
            fake_exe, _ = setup_agy(root, {"mode": "timeout"})
            out_json = root / "agy_timeout.json"
            t0 = time.perf_counter()
            r = h.run_exe(exe, ["--probe", "agy", str(out_json)], env=env, timeout=40.0, capture=False)
            dt = time.perf_counter() - t0
            assert r.returncode == 1, f"expected exit 1 got {r.returncode}"
            assert dt <= 30.0, f"agy timeout took {dt:.2f}s (> 30s)"
            got = json.loads(read_text_real(out_json))
            assert got["agy"]["ok"] is False and got["agy"]["error"] == "timeout", f"got {got}"
            time.sleep(0.2)
            assert not any_process_matching_path(fake_exe), "leftover FakeAgy process after timeout"
        finally:
            shutil.rmtree(root, ignore_errors=True)

    h.run_check("A5.timeout", test_timeout)


# ---------------- Section A6: --lang ----------------

def run_a6(h: Harness) -> None:
    if not h.want_group("A6"):
        return
    root, exe, env = h.make_sandbox()
    try:
        with LangRegGuard():
            def test_tr() -> None:
                r = h.run_exe(exe, ["--lang", "tr"], env=env)
                assert r.returncode == 0, f"exit {r.returncode}"
                val = read_lang_reg()
                assert val == "tr", f"expected registry Lang='tr' got {val!r}"

            h.run_check("A6.set_tr", test_tr)

            def test_en() -> None:
                r = h.run_exe(exe, ["--lang", "en"], env=env)
                assert r.returncode == 0, f"exit {r.returncode}"
                val = read_lang_reg()
                assert val == "en", f"expected registry Lang='en' got {val!r}"

            h.run_check("A6.set_en", test_en)
    finally:
        shutil.rmtree(root, ignore_errors=True)


# ---------------- Section A7 + C: --shot & drawing geometry ----------------

def run_a7_and_c(h: Harness) -> None:
    if not (h.want_group("A7") or h.want_group("C")):
        return
    root, exe, env = h.make_sandbox()
    try:
        now_ts = int(time.time())
        r5 = format_local_reset(now_ts + 2 * 3600 + 30 * 60, False)
        r7 = format_local_reset(now_ts + 3 * 86400 + 4 * 3600, True)
        used_5h = 16
        used_wk = 40
        usage_json = (
            f'{{"session": {{"used": {used_5h}, "reset": "{r5}"}}, '
            f'"week": {{"used": {used_wk}, "reset": "{r7}"}}, '
            f'"at": {now_ts}, "src": "statusline"}}'
        )
        (exe.parent / "usage.json").write_text(usage_json, encoding="utf-8")

        extras_obj = {
            "updated": float(now_ts),
            "agy": {
                "ok": True,
                "groups": [
                    {
                        "group": "GEMINI MODELS",
                        "weekly": {"percent": 80.0, "resets_at": float(now_ts + 4 * 86400)},
                        "five_hour": {"percent": 60.0, "resets_at": float(now_ts + 3 * 3600)},
                    },
                    {
                        "group": "CLAUDE AND GPT MODELS",
                        "weekly": {"percent": 100.0, "resets_at": None},
                        "five_hour": {"percent": 100.0, "resets_at": None},
                    },
                ],
                "error": None,
            },
            "go": {
                "ok": True,
                "data": {
                    "five_hour": {"percent": 75.0, "spend": 3.0, "limit": 12.0, "resets_at": float(now_ts + 4 * 3600), "active": True},
                    "week": {"percent": 90.0, "spend": 3.0, "limit": 30.0, "resets_at": float(now_ts + 5 * 86400)},
                    "month": {"spend": 3.0, "limit": 60.0},
                    "models": [{"model": "deepseek-v4.1-flash", "cost": 3.0}],
                },
                "error": None,
            },
        }
        (exe.parent / "extras.json").write_text(json.dumps(extras_obj), encoding="utf-8")

        shot1 = root / "shot1.png"
        shot2 = root / "shot2.png"
        shot_tr = root / "shot_tr.png"
        decoded_cache: dict[str, tuple[int, int, int, list[list[tuple[int, int, int]]]]] = {}

        def ensure_shot1() -> tuple[int, int, int, list[list[tuple[int, int, int]]]]:
            if "s1" not in decoded_cache:
                r = h.run_exe(exe, ["--shot", str(shot1)], env=env, timeout=15.0)
                assert r.returncode == 0, f"--shot exit {r.returncode}"
                assert shot1.exists(), "shot1.png not created"
                decoded_cache["s1"] = decode_png(shot1)
            return decoded_cache["s1"]

        def test_render_en() -> str:
            w, ht, ct, _ = ensure_shot1()
            assert (w, ht) == (920, 560), f"expected 920x560 got {w}x{ht}"
            return f"{w}x{ht} color_type={ct}"

        h.run_check("A7.render_en", test_render_en)

        def test_determinism() -> str:
            ensure_shot1()
            r = h.run_exe(exe, ["--shot", str(shot2)], env=env, timeout=15.0)
            assert r.returncode == 0, f"second --shot exit {r.returncode}"
            same = shot1.read_bytes() == shot2.read_bytes()
            return f"byte-identical={same}"

        h.run_check("A7.determinism", test_determinism)

        def test_render_tr() -> str:
            ensure_shot1()
            r = h.run_exe(exe, ["--shot", str(shot_tr), "tr"], env=env, timeout=15.0)
            assert r.returncode == 0, f"--shot tr exit {r.returncode}"
            assert shot_tr.exists(), "shot_tr.png not created"
            w, ht, _, _ = decode_png(shot_tr)
            assert (w, ht) == (920, 560), f"expected 920x560 got {w}x{ht}"
            diff = shot1.read_bytes() != shot_tr.read_bytes()
            assert diff, "Turkish shot is identical to English shot"
            return f"{w}x{ht} differs_from_en={diff}"

        h.run_check("A7.render_tr", test_render_tr)

        def test_mascot_color() -> None:
            _, _, _, rows = ensure_shot1()
            target = (217, 119, 87)
            missing: list[int] = []
            for row_idx in range(14):
                found = False
                for y in range(row_idx * 40, (row_idx + 1) * 40):
                    if target in rows[y]:
                        found = True
                        break
                if not found:
                    missing.append(row_idx)
            assert not missing, f"mascot color {target} missing in row(s): {missing}"

        h.run_check("C.mascot_color", test_mascot_color)

        def test_card_bounds() -> str:
            _, _, _, rows = ensure_shot1()
            bg = (32, 32, 32)
            # Check Claude card horizontal span at mid-row (y = row*40 + 20)
            spans: list[tuple[int, int]] = []
            for row_idx in range(14):
                y = row_idx * 40 + 20
                line = rows[y]
                # Find contiguous non-bg block near the right edge
                right = 919
                while right > 700 and line[right] == bg:
                    right -= 1
                left = right
                while left > 700 and line[left - 1] != bg:
                    left -= 1
                assert abs(left - 732) <= 1 and abs(right - 916) <= 1, (
                    f"row {row_idx}: card span expected ~732..916 got {left}..{right}"
                )
                spans.append((left, right))
            return f"card x={spans[0][0]}..{spans[0][1]}"

        h.run_check("C.card_bounds", test_card_bounds)

        def test_bar_lengths() -> str:
            _, _, _, rows = ensure_shot1()
            exp_5h = round(42 * (100 - used_5h) / 100)
            exp_wk = round(42 * (100 - used_wk) / 100)
            bar_x = 732 + 45
            got_5h: list[int] = []
            got_wk: list[int] = []
            for row_idx in range(14):
                f5 = measure_bar_fill(rows, bar_x, row_idx * 40 + 13, 42)
                fw = measure_bar_fill(rows, bar_x, row_idx * 40 + 27, 42)
                got_5h.append(f5)
                got_wk.append(fw)
                assert abs(f5 - exp_5h) <= 1, f"row {row_idx} 5h bar expected {exp_5h}±1 got {f5}"
                assert abs(fw - exp_wk) <= 1, f"row {row_idx} wk bar expected {exp_wk}±1 got {fw}"
            return f"5h={got_5h[0]}px (exp {exp_5h}), wk={got_wk[0]}px (exp {exp_wk})"

        h.run_check("C.bar_lengths", test_bar_lengths)

        def test_extra_cards() -> None:
            _, _, _, rows = ensure_shot1()
            bg = (32, 32, 32)
            # Row 0 (sleep): only Claude card -> x=600 at y=20 is bg
            assert rows[0 * 40 + 20][600] == bg, "row 0 should not show extra cards"
            # Row 2 (book): Gemini extra card slides out -> non-bg at x=600, y=2*40+20
            assert rows[2 * 40 + 20][600] != bg, "row 2 (book) should show Gemini extra card"
            # Row 1 (tea): both Gemini and DeepSeek cards slide out -> non-bg at x=600 and x=420
            assert rows[1 * 40 + 20][600] != bg, "row 1 (tea) should show Gemini extra card"
            assert rows[1 * 40 + 20][420] != bg, "row 1 (tea) should show DeepSeek extra card"

        h.run_check("C.extra_cards", test_extra_cards)
    finally:
        shutil.rmtree(root, ignore_errors=True)


# ---------------- Section A8 + B1-B6: Live tests ----------------

def run_live_tests(h: Harness) -> None:
    user32.SetProcessDPIAware()
    running = find_running_perch()

    # A8: Single instance
    if h.want_group("A8"):
        def test_single_instance() -> None:
            if running is None:
                raise SkipCheck("no running Perch")
            t0 = time.perf_counter()
            proc = subprocess.Popen(
                [str(h.src_exe)],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                cwd=str(h.src_exe.parent),
                creationflags=CREATE_NO_WINDOW,
            )
            try:
                rc = proc.wait(timeout=2.0)
                dt = time.perf_counter() - t0
                assert rc == 0, f"expected exit 0 got {rc} (in {dt:.2f}s)"
            except subprocess.TimeoutExpired:
                proc.terminate()
                try:
                    proc.wait(timeout=2.0)
                except subprocess.TimeoutExpired:
                    proc.kill()
                raise AssertionError("second Perch instance did not exit within 2s")

        h.run_check("A8.single_instance", test_single_instance)

    def require_window() -> tuple[int, int, Path, RECT]:
        if running is None:
            raise SkipCheck("no running Perch")
        pid, hwnd, img_path = running
        if not hwnd or not user32.IsWindowVisible(hwnd):
            raise SkipCheck("Perch window not visible")
        r = RECT()
        assert user32.GetWindowRect(hwnd, ctypes.byref(r)), "GetWindowRect failed"
        return pid, hwnd, img_path, r

    if h.want_group("B1"):
        def test_b1() -> str:
            _, _, _, r = require_window()
            tb = user32.FindWindowW("Shell_TrayWnd", None)
            assert tb, "Shell_TrayWnd not found"
            tr = RECT()
            assert user32.GetWindowRect(tb, ctypes.byref(tr)), "GetWindowRect(Shell_TrayWnd) failed"
            tray = user32.FindWindowExW(tb, 0, "TrayNotifyWnd", None)
            nr = RECT()
            right = nr.left if (tray and user32.GetWindowRect(tray, ctypes.byref(nr))) else (tr.right - 300)
            exp_l = right - 920 - 8
            exp_t = tr.top
            exp_w = 920
            exp_h = tr.bottom - tr.top
            got_w = r.right - r.left
            got_h = r.bottom - r.top
            assert (r.left, r.top, got_w, got_h) == (exp_l, exp_t, exp_w, exp_h), (
                f"expected ({exp_l}, {exp_t}, {exp_w}, {exp_h}) got ({r.left}, {r.top}, {got_w}, {got_h})"
            )
            return f"rect=({r.left},{r.top},{got_w}x{got_h})"

        h.run_check("B1.placement", test_b1)

    if h.want_group("B2"):
        def test_b2() -> str:
            _, hwnd, _, _ = require_window()
            ex = user32.GetWindowLongW(hwnd, GWL_EXSTYLE) & 0xFFFFFFFF
            req = {
                "WS_EX_TOOLWINDOW": 0x80,
                "WS_EX_NOACTIVATE": 0x08000000,
                "WS_EX_TOPMOST": 0x8,
                "WS_EX_LAYERED": 0x80000,
            }
            missing = [name for name, bit in req.items() if (ex & bit) != bit]
            assert not missing, f"missing ExStyle bits: {missing} (exstyle=0x{ex:08X})"
            return f"exstyle=0x{ex:08X}"

        h.run_check("B2.styles", test_b2)

    if h.want_group("B3"):
        def test_b3() -> None:
            _, hwnd, _, r = require_window()
            tb = user32.FindWindowW("Shell_TrayWnd", None)
            assert tb, "Shell_TrayWnd not found"

            # Empty spot: left third, top row (avoid stars at y>=2 by using y = top + 1, x = left + 4)
            pt_empty = POINT(r.left + 4, r.top + 1)
            h_empty = user32.WindowFromPoint(pt_empty)
            assert h_empty, "WindowFromPoint returned NULL at empty spot"
            root_empty = user32.GetAncestor(h_empty, GA_ROOT)
            assert root_empty != hwnd, f"empty spot hit Perch (hwnd=0x{hwnd:X})"
            assert root_empty == tb, f"empty spot root 0x{root_empty:X} != Shell_TrayWnd 0x{tb:X}"

            # Claude card: x = right - 100, mid height
            pt_card = POINT(r.right - 100, (r.top + r.bottom) // 2)
            h_card = user32.WindowFromPoint(pt_card)
            assert h_card, "WindowFromPoint returned NULL at Claude card"
            root_card = user32.GetAncestor(h_card, GA_ROOT)
            assert root_card == hwnd, f"card spot root 0x{root_card:X} != Perch 0x{hwnd:X}"

        h.run_check("B3.hit_test", test_b3)

    if h.want_group("B4"):
        def test_b4() -> str:
            _, hwnd, _, _ = require_window()
            tb = user32.FindWindowW("Shell_TrayWnd", None)
            assert tb, "Shell_TrayWnd not found"

            def is_below_taskbar() -> bool:
                cur = user32.GetWindow(hwnd, GW_HWNDPREV)
                while cur:
                    if cur == tb:
                        return True
                    cur = user32.GetWindow(cur, GW_HWNDPREV)
                return False

            trials_ms: list[float] = []
            for _ in range(10):
                user32.SetWindowPos(tb, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)
                t0 = time.perf_counter()
                deadline = t0 + 1.0
                while is_below_taskbar() and time.perf_counter() < deadline:
                    time.sleep(0.002)
                elapsed_ms = (time.perf_counter() - t0) * 1000.0
                assert not is_below_taskbar(), f"Perch stayed below taskbar after {elapsed_ms:.1f}ms"
                trials_ms.append(elapsed_ms)
                time.sleep(0.05)

            max_ms = max(trials_ms)
            avg_ms = sum(trials_ms) / len(trials_ms)
            assert max_ms <= 250.0, f"max recovery {max_ms:.1f}ms > 250ms (avg {avg_ms:.1f}ms)"
            return f"10 trials max={max_ms:.1f}ms avg={avg_ms:.1f}ms"

        h.run_check("B4.z_order", test_b4)

    if h.want_group("B5"):
        def test_b5() -> str:
            _, _, img_path, r = require_window()
            state_dir = img_path.parent / "state"
            now_ts = time.time()
            if state_dir.exists():
                for f in state_dir.glob("*.txt"):
                    if f.name == "parity-test.txt":
                        continue
                    try:
                        parts = read_text_real(f).strip().split("|")
                        if len(parts) >= 3 and parts[0] in ("think", "tool", "wait"):
                            if (now_ts - int(parts[2])) < 900:
                                raise SkipCheck(f"user Claude session busy ({f.name}: {parts[0]})")
                    except SkipCheck:
                        raise
                    except Exception:
                        pass

            w = r.right - r.left
            ht = r.bottom - r.top
            before = capture_screen_rect(r.left, r.top, w, ht)
            test_state = state_dir / "parity-test.txt"
            state_dir.mkdir(exist_ok=True)
            try:
                test_state.write_text(f"tool|Edit|{int(time.time())}", encoding="utf-8")
                time.sleep(1.0)
                after = capture_screen_rect(r.left, r.top, w, ht)
                # Compare bubble area left of cards (x < w - 200)
                changed = 0
                bubble_px = 0
                scan_w = max(0, w - 200)
                for y in range(ht):
                    b_row = before[y]
                    a_row = after[y]
                    for x in range(scan_w):
                        p1, p2 = b_row[x], a_row[x]
                        if abs(p1[0] - p2[0]) + abs(p1[1] - p2[1]) + abs(p1[2] - p2[2]) > 30:
                            changed += 1
                        if p2[0] > 220 and p2[1] > 220 and p2[2] > 215:
                            bubble_px += 1
                assert changed >= 50 and bubble_px >= 50, (
                    f"bubble area did not show busy bubble (changed={changed}px, bubble_px={bubble_px}px)"
                )
                return f"changed={changed}px bubble_px={bubble_px}px"
            finally:
                try:
                    if test_state.exists():
                        test_state.unlink()
                except Exception:
                    pass

        h.run_check("B5.state_file", test_b5)

    if h.want_group("B6"):
        def test_b6() -> str:
            _, _, img_path, r = require_window()
            usage_path = img_path.parent / "usage.json"
            existed = usage_path.exists()
            backup_bytes = usage_path.read_bytes() if existed else None
            w = r.right - r.left
            ht = r.bottom - r.top
            bar_x = w - 4 - 184 + 45
            bar_y = ht // 2 - 7
            try:
                t1 = int(time.time())
                usage_path.write_text(
                    f'{{"session": {{"used": 5, "reset": ""}}, "week": {{"used": 5, "reset": ""}}, "at": {t1}, "src": "statusline"}}',
                    encoding="utf-8",
                )
                time.sleep(1.0)
                cap1 = capture_screen_rect(r.left, r.top, w, ht)
                fill1 = measure_bar_fill(cap1, bar_x, bar_y, 42)

                t2 = int(time.time()) + 1
                usage_path.write_text(
                    f'{{"session": {{"used": 80, "reset": ""}}, "week": {{"used": 80, "reset": ""}}, "at": {t2}, "src": "statusline"}}',
                    encoding="utf-8",
                )
                time.sleep(1.0)
                cap2 = capture_screen_rect(r.left, r.top, w, ht)
                fill2 = measure_bar_fill(cap2, bar_x, bar_y, 42)

                exp1 = round(42 * 95 / 100)  # 40
                exp2 = round(42 * 20 / 100)  # 8
                assert abs(fill1 - exp1) <= 2, f"5% used bar fill expected {exp1}±2 got {fill1}"
                assert abs(fill2 - exp2) <= 2, f"80% used bar fill expected {exp2}±2 got {fill2}"
                return f"used=5->fill={fill1}px, used=80->fill={fill2}px"
            finally:
                if existed and backup_bytes is not None:
                    usage_path.write_bytes(backup_bytes)
                elif not existed and usage_path.exists():
                    usage_path.unlink()

        h.run_check("B6.usage_reload", test_b6)


# ---------------- Section B7: Perf ----------------

def _read_proc_metrics(pid: int) -> dict[str, float]:
    hproc = kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, False, pid)
    if not hproc:
        raise OSError(f"OpenProcess({pid}) failed: {ctypes.get_last_error()}")
    try:
        pmc = PROCESS_MEMORY_COUNTERS_EX()
        pmc.cb = ctypes.sizeof(PROCESS_MEMORY_COUNTERS_EX)
        if not psapi.GetProcessMemoryInfo(hproc, ctypes.byref(pmc), pmc.cb):
            raise OSError(f"GetProcessMemoryInfo failed: {ctypes.get_last_error()}")
        ct, et, kt, ut = FILETIME(), FILETIME(), FILETIME(), FILETIME()
        if not kernel32.GetProcessTimes(hproc, ctypes.byref(ct), ctypes.byref(et), ctypes.byref(kt), ctypes.byref(ut)):
            raise OSError(f"GetProcessTimes failed: {ctypes.get_last_error()}")
        k100 = (kt.dwHighDateTime << 32) | kt.dwLowDateTime
        u100 = (ut.dwHighDateTime << 32) | ut.dwLowDateTime
        gdi = user32.GetGuiResources(hproc, GR_GDIOBJECTS)
        usr = user32.GetGuiResources(hproc, GR_USEROBJECTS)
        return {
            "ws_mb": pmc.WorkingSetSize / (1024 * 1024),
            "priv_mb": pmc.PrivateUsage / (1024 * 1024),
            "cpu_100ns": float(k100 + u100),
            "gdi": int(gdi),
            "user": int(usr),
        }
    finally:
        kernel32.CloseHandle(hproc)


def run_perf(h: Harness) -> None:
    if not h.want_group("B7"):
        return

    def test_b7() -> str:
        running = find_running_perch()
        if running is None:
            raise SkipCheck("no running Perch")
        pid, _, img_path = running
        win_sec = max(2.0, h.perf_secs)

        m_start = _read_proc_metrics(pid)
        t0 = time.perf_counter()
        time.sleep(win_sec)
        t1 = time.perf_counter()
        m_idle = _read_proc_metrics(pid)
        cpu_idle = ((m_idle["cpu_100ns"] - m_start["cpu_100ns"]) / ((t1 - t0) * 1e7)) * 100.0

        # Busy window using temporary parity-test.txt
        state_dir = img_path.parent / "state"
        test_state = state_dir / "parity-test.txt"
        state_dir.mkdir(exist_ok=True)
        try:
            test_state.write_text(f"tool|Edit|{int(time.time())}", encoding="utf-8")
            time.sleep(0.7)
            m_b0 = _read_proc_metrics(pid)
            tb0 = time.perf_counter()
            time.sleep(win_sec)
            tb1 = time.perf_counter()
            m_b1 = _read_proc_metrics(pid)
            cpu_busy = ((m_b1["cpu_100ns"] - m_b0["cpu_100ns"]) / ((tb1 - tb0) * 1e7)) * 100.0
        finally:
            try:
                if test_state.exists():
                    test_state.unlink()
            except Exception:
                pass

        print("\n--- B7 Performance Metrics ---")
        print(f"{'Metric':<24} {'Start':>10} {'After Idle':>12} {'After Busy':>12}")
        print(f"{'Working Set (MB)':<24} {m_start['ws_mb']:>10.2f} {m_idle['ws_mb']:>12.2f} {m_b1['ws_mb']:>12.2f}")
        print(f"{'Private Bytes (MB)':<24} {m_start['priv_mb']:>10.2f} {m_idle['priv_mb']:>12.2f} {m_b1['priv_mb']:>12.2f}")
        print(f"{'GDI Handles':<24} {m_start['gdi']:>10d} {m_idle['gdi']:>12d} {m_b1['gdi']:>12d}")
        print(f"{'USER Handles':<24} {m_start['user']:>10d} {m_idle['user']:>12d} {m_b1['user']:>12d}")
        print(f"{'CPU % (idle ' + str(int(win_sec)) + 's)':<24} {'':>10} {cpu_idle:>11.2f}% {'':>12}")
        print(f"{'CPU % (busy ' + str(int(win_sec)) + 's)':<24} {'':>10} {'':>12} {cpu_busy:>11.2f}%")
        print("------------------------------")

        return (
            f"ws={m_b1['ws_mb']:.2f}MB priv={m_b1['priv_mb']:.2f}MB "
            f"cpu_idle={cpu_idle:.2f}% cpu_busy={cpu_busy:.2f}% "
            f"gdi={m_start['gdi']}->{m_b1['gdi']} user={m_start['user']}->{m_b1['user']}"
        )

    h.run_check("B7.perf", test_b7)


# ---------------- Main ----------------

def main() -> int:
    parser = argparse.ArgumentParser(description="Perch parity test harness")
    parser.add_argument("--exe", required=True, help="Path to Perch executable (e.g. dev.exe or Perch.exe)")
    parser.add_argument("--live", action="store_true", help="Include live checks A8 and B1-B6 against running Perch")
    parser.add_argument("--perf", action="store_true", help="Include B7 performance sampling against running Perch")
    parser.add_argument("--only", help="Comma-separated test IDs or prefixes to run (e.g. A1,A3,C)")
    parser.add_argument("--json", dest="json_path", help="Write JSON report {id: {status, detail, ms}}")
    parser.add_argument("--perf-secs", type=float, default=5.0, help="Sampling window in seconds for each B7 phase (default 5)")
    args = parser.parse_args()

    exe_path = Path(args.exe)
    if not exe_path.is_file():
        print(f"ERROR: executable not found: {exe_path}", file=sys.stderr)
        return 2

    only = args.only.split(",") if args.only else None
    h = Harness(exe_path, only, args.perf_secs)
    try:
        run_a1(h)
        run_a2(h)
        run_a3(h)
        run_a4(h)
        run_a5(h)
        run_a6(h)
        run_a7_and_c(h)
        if args.live:
            run_live_tests(h)
        if args.perf:
            run_perf(h)
    finally:
        h.close()

    if args.json_path:
        out = Path(args.json_path)
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(json.dumps(h.results, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    passed = sum(1 for v in h.results.values() if v["status"] == "PASS")
    failed = sum(1 for v in h.results.values() if v["status"] == "FAIL")
    skipped = sum(1 for v in h.results.values() if v["status"] == "SKIP")
    print(f"\nSummary: {passed} PASS, {failed} FAIL, {skipped} SKIP (total {len(h.results)})")
    return 1 if failed > 0 else 0


if __name__ == "__main__":
    sys.exit(main())
