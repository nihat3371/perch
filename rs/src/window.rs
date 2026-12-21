use std::ffi::c_void;
use std::fs;
use std::mem::size_of;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::{Instant, SystemTime};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_SUCCESS, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    CreateDIBSection, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    EndPaint, GetDC, GetMonitorInfoW, GetPixel, InvalidateRect, MonitorFromWindow, ReleaseDC,
    SelectObject, HBITMAP, HDC, MONITORINFO, MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows_sys::Win32::Graphics::GdiPlus::{
    GdipCreateFromHDC, GdipDeleteGraphics, GpGraphics,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows_sys::Win32::System::SystemInformation::{
    GetTickCount, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, SetProcessWorkingSetSize,
};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_TAB_CLASSES, ICC_WIN95_CLASSES, INITCOMMONCONTROLSEX,
    TOOLTIPS_CLASSW, TTF_IDISHWND, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_SETMAXTIPWIDTH,
    TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CheckMenuRadioItem, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, FindWindowExW, FindWindowW, GetClassNameW, GetCursorPos,
    GetForegroundWindow, GetMessageW, GetSystemMetrics, GetWindow, GetWindowLongPtrW,
    GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, KillTimer,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW, SetCursor,
    SetForegroundWindow, SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TrackPopupMenu, TranslateMessage, CW_USEDEFAULT, GWLP_USERDATA, GWL_EXSTYLE, GW_HWNDPREV,
    HCURSOR, HTCLIENT, HWND_TOPMOST, IDC_ARROW, IDC_HAND, LWA_COLORKEY, MA_NOACTIVATE,
    MF_BYCOMMAND, MF_CHECKED, MF_POPUP, MF_STRING, MF_UNCHECKED, MSG, SM_CYSCREEN, IsZoomed, GWL_STYLE, WS_CAPTION,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_RESTORE, SW_SHOWNOACTIVATE, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_APP, WM_CONTEXTMENU, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::draw::{draw_scene, DrawRes, GdipGuard};
use crate::hook::strip_bom_utf8;
use crate::lang::{self, to_wide};
use crate::quota::{self, Quota};
use crate::readers;
use crate::status;
use crate::scene::{Rgb, Scene};
use crate::time_util::now_unix_secs;

const WIN_W: i32 = 920;
const TIMER_ANIM: usize = 1;
const TIMER_WATCH: usize = 2;

const WM_APP_QUOTA_DONE: u32 = WM_APP + 1;
const WM_APP_EXTRAS_DONE: u32 = WM_APP + 2;

const EVENT_OBJECT_REORDER: u32 = 0x8004;
const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;

const IDM_REFRESH: u32 = 1001;
const IDM_TEA: u32 = 1002;
const IDM_AUTOSTART: u32 = 1003;
const IDM_LANG_EN: u32 = 1004;
const IDM_LANG_TR: u32 = 1005;
const IDM_QUIT: u32 = 1006;
const IDM_FOCUS_AUTO: u32 = 1007;
const IDM_FOCUS_ON: u32 = 1008;
const IDM_FOCUS_OFF: u32 = 1009;

const IDLE_STREAK_BREAK_SECS: f64 = 60.0;
const FOCUS_ON_ACTIVE_SECS: f64 = 20.0 * 60.0;
const FOCUS_ON_PID_SECS: f64 = 10.0 * 60.0;
const GLANCE_MAX_SECS: f64 = 30.0;
const FOCUS_OFF_IDLE_SECS: f64 = 120.0;
const FOCUS_OFF_SWITCH_SECS: f64 = 60.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FocusSetting {
    Auto = 0,
    On = 1,
    Off = 2,
}

#[derive(Default, Debug, Clone)]
struct DeepWorkState {
    active_since: Option<f64>,
    primary_pid: Option<u32>,
    primary_since: f64,
    away_since: Option<f64>,
    other_pid: Option<u32>,
    other_since: f64,
    focus: bool,
}

/// Pure decision function for Auto ("deep work") focus mode.
fn deep_work_step(
    state: &mut DeepWorkState,
    now: f64,
    idle_secs: f64,
    fg_pid: Option<u32>,
) -> bool {
    if idle_secs >= IDLE_STREAK_BREAK_SECS {
        state.active_since = None;
    } else if state.active_since.is_none() {
        state.active_since = Some(now);
    }

    if let Some(pid) = fg_pid {
        match state.primary_pid {
            None => {
                state.primary_pid = Some(pid);
                state.primary_since = now;
                state.away_since = None;
                state.other_pid = None;
            }
            Some(primary) if pid == primary => {
                if let Some(away) = state.away_since.take() {
                    if now - away >= GLANCE_MAX_SECS {
                        state.primary_since = now;
                    }
                }
                state.other_pid = None;
            }
            Some(_) => {
                let away = *state.away_since.get_or_insert(now);
                if state.other_pid != Some(pid) {
                    state.other_pid = Some(pid);
                    state.other_since = now;
                }
                if !state.focus && now - away >= GLANCE_MAX_SECS {
                    state.primary_pid = Some(pid);
                    state.primary_since = state.other_since;
                    state.away_since = None;
                    state.other_pid = None;
                }
            }
        }
    }

    if state.focus {
        if idle_secs >= FOCUS_OFF_IDLE_SECS {
            state.focus = false;
        } else if let (Some(pid), Some(away)) = (fg_pid, state.away_since) {
            if state.primary_pid != Some(pid) && now - away >= FOCUS_OFF_SWITCH_SECS {
                state.focus = false;
                state.primary_pid = Some(pid);
                state.primary_since = state.other_since;
                state.away_since = None;
                state.other_pid = None;
            }
        }
    }

    if !state.focus {
        let active_ok = state
            .active_since
            .is_some_and(|s| now - s >= FOCUS_ON_ACTIVE_SECS);
        let pid_ok = state.primary_pid.is_some()
            && state.away_since.is_none()
            && now - state.primary_since >= FOCUS_ON_PID_SECS;
        if active_ok && pid_ok {
            state.focus = true;
        }
    }

    state.focus
}

static FILE_LOCK: Mutex<()> = Mutex::new(());
static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);

#[inline]
fn colorref(c: Rgb) -> u32 {
    (c.r as u32) | ((c.g as u32) << 8) | ((c.b as u32) << 16)
}

fn trim_working_set() {
    unsafe {
        SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

fn running_any(names: &[&str]) -> bool {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut found = false;
        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                let end = pe
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(pe.szExeFile.len());
                if let Ok(exe) = String::from_utf16(&pe.szExeFile[..end]) {
                    let low = exe.to_ascii_lowercase();
                    let stem = low.strip_suffix(".exe").unwrap_or(&low);
                    if names.iter().any(|n| stem.eq_ignore_ascii_case(n)) {
                        found = true;
                        break;
                    }
                }
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        found
    }
}

fn eq_ascii_u16(wide: &[u16], ascii: &str) -> bool {
    wide.len() == ascii.len() && wide.iter().zip(ascii.bytes()).all(|(&w, b)| w == b as u16)
}

fn idle_seconds() -> f64 {
    unsafe {
        let mut lii = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if GetLastInputInfo(&mut lii) == 0 {
            return 0.0;
        }
        GetTickCount().wrapping_sub(lii.dwTime) as f64 / 1000.0
    }
}

fn foreground_pid(self_hwnd: HWND) -> Option<u32> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() || fg == self_hwnd {
            return None;
        }
        let mut buf = [0u16; 64];
        let n = GetClassNameW(fg, buf.as_mut_ptr(), buf.len() as i32);
        if n > 0 {
            let cls = &buf[..n as usize];
            if eq_ascii_u16(cls, "Shell_TrayWnd")
                || eq_ascii_u16(cls, "Progman")
                || eq_ascii_u16(cls, "WorkerW")
            {
                return None;
            }
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(fg, &mut pid);
        if pid == 0 || pid == GetCurrentProcessId() {
            None
        } else {
            Some(pid)
        }
    }
}

fn focus_setting_get() -> FocusSetting {
    let subkey = to_wide("Software\\Perch");
    let val = to_wide("Focus");
    unsafe {
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey)
            != ERROR_SUCCESS
        {
            return FocusSetting::Auto;
        }
        let mut ty: u32 = 0;
        let mut data: u32 = 0;
        let mut cb: u32 = size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            hkey,
            val.as_ptr(),
            null_mut(),
            &mut ty,
            &mut data as *mut u32 as *mut u8,
            &mut cb,
        ) == ERROR_SUCCESS
            && ty == REG_DWORD
            && cb == size_of::<u32>() as u32;
        RegCloseKey(hkey);
        if !ok {
            return FocusSetting::Auto;
        }
        match data {
            1 => FocusSetting::On,
            2 => FocusSetting::Off,
            _ => FocusSetting::Auto,
        }
    }
}

fn focus_setting_set(setting: FocusSetting) {
    let subkey = to_wide("Software\\Perch");
    let val = to_wide("Focus");
    let data: u32 = setting as u32;
    unsafe {
        let mut hkey: HKEY = null_mut();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null(),
            &mut hkey,
            null_mut(),
        ) != ERROR_SUCCESS
        {
            return;
        }
        RegSetValueExW(
            hkey,
            val.as_ptr(),
            0,
            REG_DWORD,
            &data as *const u32 as *const u8,
            size_of::<u32>() as u32,
        );
        RegCloseKey(hkey);
    }
}

fn auto_start_get() -> bool {
    let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let val = to_wide("Perch");
    unsafe {
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey)
            != ERROR_SUCCESS
        {
            return false;
        }
        let mut cb = 0u32;
        let exists = RegQueryValueExW(
            hkey,
            val.as_ptr(),
            null_mut(),
            null_mut(),
            null_mut(),
            &mut cb,
        ) == ERROR_SUCCESS;
        RegCloseKey(hkey);
        exists
    }
}

fn auto_start_set(enable: bool) {
    let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let val = to_wide("Perch");
    unsafe {
        let mut hkey: HKEY = null_mut();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null(),
            &mut hkey,
            null_mut(),
        ) != ERROR_SUCCESS
        {
            return;
        }
        if enable {
            if let Ok(exe) = std::env::current_exe() {
                let quoted = format!("\"{}\"", exe.to_string_lossy());
                let data = to_wide(&quoted);
                RegSetValueExW(
                    hkey,
                    val.as_ptr(),
                    0,
                    REG_SZ,
                    data.as_ptr() as *const u8,
                    (data.len() * 2) as u32,
                );
            }
        } else {
            RegDeleteValueW(hkey, val.as_ptr());
        }
        RegCloseKey(hkey);
    }
}

struct OffscreenBuf {
    mem_dc: HDC,
    hbmp: HBITMAP,
    old_obj: *mut c_void,
    graphics: *mut GpGraphics,
    w: i32,
    h: i32,
}

impl OffscreenBuf {
    // A 32bpp DIB section like WinForms BufferedGraphics; GDI+ over a device-compatible bitmap
    // cost ~2x the CPU per frame.
    fn new(w: i32, h: i32) -> Self {
        unsafe {
            let screen = GetDC(null_mut());
            let mem_dc = CreateCompatibleDC(screen);
            ReleaseDC(null_mut(), screen);
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w;
            bmi.bmiHeader.biHeight = -h;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            let mut bits: *mut c_void = null_mut();
            let hbmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let old_obj = SelectObject(mem_dc, hbmp as *mut c_void);
            let mut graphics: *mut GpGraphics = null_mut();
            GdipCreateFromHDC(mem_dc, &mut graphics);
            Self {
                mem_dc,
                hbmp,
                old_obj,
                graphics,
                w,
                h,
            }
        }
    }

    fn ensure_size(&mut self, w: i32, h: i32) {
        if self.w == w && self.h == h {
            return;
        }
        *self = Self::new(w, h);
    }
}

impl Drop for OffscreenBuf {
    fn drop(&mut self) {
        unsafe {
            if !self.graphics.is_null() {
                GdipDeleteGraphics(self.graphics);
            }
            if !self.mem_dc.is_null() {
                SelectObject(self.mem_dc, self.old_obj);
                DeleteObject(self.hbmp as *mut c_void);
                DeleteDC(self.mem_dc);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct WinRect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

fn spot() -> Option<WinRect> {
    // Tests run the whole program without ever showing it on the user's taskbar
    if std::env::var_os("PERCH_HIDDEN").is_some() {
        return None;
    }
    unsafe {
        let tb = FindWindowW(to_wide("Shell_TrayWnd").as_ptr(), null());
        if tb.is_null() {
            return None;
        }
        let mut t = std::mem::zeroed();
        if GetWindowRect(tb, &mut t) == 0 {
            return None;
        }
        let tray = FindWindowExW(tb, null_mut(), to_wide("TrayNotifyWnd").as_ptr(), null());
        let mut n = std::mem::zeroed();
        let right = if !tray.is_null() && GetWindowRect(tray, &mut n) != 0 {
            n.left
        } else {
            t.right - 300
        };
        if t.bottom - t.top > t.right - t.left {
            return None;
        }
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        if t.top >= screen_h - 4 {
            return None;
        }
        Some(WinRect {
            x: right - WIN_W - 8,
            y: t.top,
            w: WIN_W,
            h: t.bottom - t.top,
        })
    }
}

fn sample_pixel(x: i32, y: i32) -> Option<Rgb> {
    unsafe {
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return None;
        }
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, 1, 1);
        let old = SelectObject(mem, bmp as *mut c_void);
        let ok = BitBlt(mem, 0, 0, 1, 1, screen, x, y, SRCCOPY);
        let px = if ok != 0 { GetPixel(mem, 0, 0) } else { u32::MAX };
        SelectObject(mem, old);
        DeleteObject(bmp as *mut c_void);
        DeleteDC(mem);
        ReleaseDC(null_mut(), screen);
        if px == u32::MAX {
            None
        } else {
            Some(Rgb::new(
                (px & 0xFF) as u8,
                ((px >> 8) & 0xFF) as u8,
                ((px >> 16) & 0xFF) as u8,
            ))
        }
    }
}

/// Automatic reads wait while free RAM is below this (700 MB, about one Claude read at its peak).
const MIN_FREE_RAM: u64 = 700 * 1024 * 1024;

/// Free physical RAM in bytes (u64::MAX if Windows does not tell).
fn free_ram() -> u64 {
    unsafe {
        let mut ms: MEMORYSTATUSEX = std::mem::zeroed();
        ms.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut ms) == 0 {
            return u64::MAX;
        }
        ms.ullAvailPhys
    }
}

/// True when an automatic quota read must wait: a full-screen app (game) is in front, or RAM is tight and
/// the last read was under 15 minutes ago. On an 8 GB computer RAM can be tight all day, so it only slows
/// the reads down.
fn hold_read(fullscreen: bool, avail_bytes: u64, minutes_since: f64) -> bool {
    fullscreen || (avail_bytes < MIN_FREE_RAM && minutes_since < 15.0)
}

fn fullscreen_app() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return false;
        }
        let mut buf = [0u16; 64];
        let n = GetClassNameW(fg, buf.as_mut_ptr(), buf.len() as i32);
        if n > 0 {
            if let Ok(cls) = String::from_utf16(&buf[..n as usize]) {
                if matches!(cls.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
                    return false;
                }
            }
        }
        let mut r = std::mem::zeroed();
        if GetWindowRect(fg, &mut r) == 0 {
            return false;
        }
        // A maximized window with a title bar is ordinary work, even when an auto-hide taskbar lets it fill the screen
        if IsZoomed(fg) != 0 && (GetWindowLongPtrW(fg, GWL_STYLE) as u32 & WS_CAPTION) == WS_CAPTION {
            return false;
        }
        // Compare with the window's own monitor, so a game on a second screen counts too
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
            return false;
        }
        let m = mi.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

fn below_taskbar(hwnd: HWND) -> bool {
    unsafe {
        let tb = FindWindowW(to_wide("Shell_TrayWnd").as_ptr(), null());
        if tb.is_null() {
            return false;
        }
        let mut h = GetWindow(hwnd, GW_HWNDPREV);
        while !h.is_null() {
            if h == tb {
                return true;
            }
            h = GetWindow(h, GW_HWNDPREV);
        }
        false
    }
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _id_obj: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    let raw = MAIN_HWND.load(Ordering::Relaxed);
    if raw == 0 {
        return;
    }
    let hwnd = raw as HWND;
    if IsWindowVisible(hwnd) != 0 && below_taskbar(hwnd) {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE,
        );
    }
}

struct AppState {
    hwnd: HWND,
    tooltip: HWND,
    tip_cb_size: u32,
    dir: PathBuf,
    sc: Scene,
    res: DrawRes,
    buf: OffscreenBuf,
    bg: Rgb,
    win_x: i32,
    win_y: i32,
    win_h: i32,
    visible: bool,
    bg_tick: u32,
    bg_pending: Option<Rgb>,
    anim_interval: u32,
    clock: Instant,
    last_tick: f64,
    done_at: f64,
    refreshing: bool,
    extra_refreshing: bool,
    was_over_cards: bool,
    solid: bool,
    was_calm: bool,
    last_quota: Option<Instant>,
    last_extra: Option<Instant>,
    claude_used: Option<Instant>,
    other_used: Option<Instant>,
    last_proc_scan: Option<Instant>,
    usage_seen: Option<SystemTime>,
    hook: HWINEVENTHOOK,
    wait_hwnd: usize,
    waits: Vec<(String,usize,i64)>,
    accounts: crate::accounts::Monitor,
    claude_profiles: Vec<(String,PathBuf)>,
    last_profile_scan: Option<Instant>,
    claude_active: bool,
    probe_failed: bool,
    wait_tip_active: bool,
    cur_arrow: HCURSOR,
    cur_hand: HCURSOR,
    focus_setting: FocusSetting,
    deep_work: DeepWorkState,
    claude_stuck: u8,
    // Failed reads in a row, see retry_wait()
    claude_fails: u32,
    extra_fails: u32,
    // Claude Code's login file when it was last seen signed out: a change means the user signed in
    login_seen: Option<SystemTime>,
    agy_out: bool,
    // Per Claude window (5h, week): its reset time and what was said about it (1 pace, 2 nearly used up)
    warned: [(i64, u8); 2],
}

/// What is new to say about a window: (its reset time, 1 ends early at this pace / 2 nearly used up).
/// None when that, or something worse, was already said about the same window.
fn quota_news(q: &Quota, row: usize, (seen, told): (i64, u8)) -> Option<(i64, u8)> {
    let (used, text) = if row == 0 { (q.su, &q.sr) } else { (q.wu, &q.wr) };
    let reset = quota::reset_at(text, q.at)?;
    let level = if q.row_reset(row) {
        0
    } else if used >= 90 {
        2
    } else {
        q.runs_out(row).is_some() as u8
    };
    // reset times of one window differ by a few minutes between readings
    let told = if (seen - reset).abs() < 1800 { told } else { 0 };
    (level > told).then_some((reset, level))
}

pub fn left_label(left: i32) -> String {
    format!("{}{}", lang::pct(left), lang::t(" left", " kaldı"))
}

/// "At this pace, out by 03:40"
pub fn pace_text(end: i64, row: usize) -> String {
    let at = lang::months(&crate::time_util::format_local_reset(end, row == 1));
    let label = if row == 0 {
        lang::t("At this pace, out by", "Bu hızla kota biter:")
    } else {
        lang::t("At this pace, weekly quota out by", "Bu hızla haftalık kota biter:")
    };
    format!("{} {}", label, at)
}

/// One tool in the tooltip, plus a line when it will not last until its reset.
pub fn quota_lines(name: &str, q: &Quota) -> Vec<String> {
    let row = |u: i32, r: &str| match (u, r.is_empty()) {
        (u, _) if u < 0 => "—".to_string(),
        (u, true) => left_label(100 - u),
        (u, false) => format!("{} ({})", left_label(100 - u), lang::months(r)),
    };
    let mut out = vec![format!(
        "{}  ·  {}{}  ·  {}{}  ·  {}",
        name,
        lang::t("5 hours: ", "5 saat: "),
        row(q.su, &q.sr),
        lang::t("week: ", "hafta: "),
        row(q.wu, &q.wr),
        q.age_text()
    )];
    for r in 0..2 {
        if let Some(end) = q.runs_out(r) {
            out.push(format!("    {}", pace_text(end, r)));
        }
    }
    out
}

/// Minutes to wait after a failed read. A single failure must not leave a card old for an hour,
/// and a tool that needs the user (signed out, first-run setup) must not be started over and over.
fn retry_wait(fails: u32, needs_user: bool) -> f64 {
    match fails {
        0 => 0.0,
        _ if needs_user => 60.0,
        1 => 2.0,
        2 => 5.0,
        3 => 15.0,
        _ => 60.0,
    }
}

/// Only the timestamp is read, never the contents.
fn login_file_time() -> Option<SystemTime> {
    fs::metadata(readers::user_profile().join(".claude\\.credentials.json"))
        .and_then(|m| m.modified())
        .ok()
}

fn live_state(st:&str,age:i64,valid:bool)->bool{
    match st {"wait"=>age<900||valid,"think"|"tool"=>age<900,_=>false}
}

impl AppState {
    fn new(hwnd: HWND, dir: PathBuf) -> Self {
        let seed = unsafe { GetTickCount() as i32 };
        let mut sc = Scene::new(WIN_W, seed);
        sc.cast = crate::cast::Cast::load(&dir);
        sc.q = Quota::load(&dir);
        sc.extra = Quota::load_extras(&dir);

        let focus_setting = focus_setting_get();
        let deep_work = DeepWorkState::default();
        sc.set_focus(focus_setting == FocusSetting::On);

        let usage_seen = fs::metadata(dir.join("usage.json"))
            .and_then(|m| m.modified())
            .ok();
        let (tooltip, tip_cb_size) = create_tooltip(hwnd);
        let (cur_arrow, cur_hand) = unsafe {
            (
                LoadCursorW(null_mut(), IDC_ARROW),
                LoadCursorW(null_mut(), IDC_HAND),
            )
        };
        let hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_REORDER,
                EVENT_OBJECT_REORDER,
                null_mut(),
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        Self {
            hwnd,
            tooltip,
            tip_cb_size,
            accounts:crate::accounts::Monitor::new(&dir),
            dir,
            sc,
            res: DrawRes::new(),
            buf: OffscreenBuf::new(WIN_W, 40),
            bg: Rgb::new(32, 32, 32),
            win_x: 0,
            win_y: 0,
            win_h: 40,
            visible: true,
            bg_tick: 0,
            bg_pending: None,
            anim_interval: 0,
            clock: Instant::now(),
            last_tick: 0.0,
            done_at: -99.0,
            refreshing: false,
            extra_refreshing: false,
            was_over_cards: false,
            solid: true,
            was_calm: false,
            last_quota: None,
            last_extra: None,
            claude_used: None,
            other_used: None,
            last_proc_scan: None,
            usage_seen,
            hook,
            wait_hwnd: 0,
            waits:vec![],claude_profiles:vec![],last_profile_scan:None,claude_active:false,probe_failed:false,
            wait_tip_active: false,
            cur_arrow,
            cur_hand,
            focus_setting,
            deep_work,
            claude_stuck: 0,
            claude_fails: 0,
            extra_fails: 0,
            login_seen: None,
            agy_out: false,
            warned: [(0, 0); 2],
        }
    }

    fn has_wait_target(&self) -> bool {
        self.sc.state == "wait"
            && self.wait_hwnd != 0
            && unsafe { IsWindow(self.wait_hwnd as HWND) != 0 }
    }

    fn startup(&mut self) {
        self.set_anim_timer(if self.sc.calm() { 110 } else { 40 });
        unsafe {
            SetTimer(self.hwnd, TIMER_WATCH, 500, None);
        }
        self.place(true);
        self.read_states();
        // Like every automatic read, the startup read waits for a game to end
        // (watch() then reads soon after, see last_quota / last_extra).
        if !fullscreen_app() {
            self.refresh_quota();
            self.refresh_extras();
        }
        self.update_tip();
        if !self.sc.focus {
            self.sc.greet();
            self.sc.show_extra(8.0);
        }
        if spot().is_none() {
            return; // watch() shows it once there is a place for it
        }
        unsafe {
            ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            InvalidateRect(self.hwnd, null(), 0);
        }
    }

    fn set_anim_timer(&mut self, interval: u32) {
        if self.anim_interval == interval {
            return;
        }
        self.anim_interval = interval;
        unsafe {
            if interval == 0 {
                KillTimer(self.hwnd, TIMER_ANIM);
            } else {
                SetTimer(self.hwnd, TIMER_ANIM, interval, None);
            }
        }
    }

    /// The taskbar color (= color key) can change: a wrong sample, a theme switch. Re-check it every 5 s while
    /// visible; take a new color only when two checks in a row agree, so a passing popup cannot fool it.
    fn recheck_bg(&mut self) {
        self.bg_tick = self.bg_tick.wrapping_add(1);
        if self.bg_tick % 10 != 0 {
            return;
        }
        let Some(r) = spot() else { return };
        let Some(c) = sample_pixel(r.x - 4, r.y + r.h / 2) else { return };
        if c != self.bg && self.bg_pending == Some(c) {
            self.bg = c;
            unsafe {
                SetLayeredWindowAttributes(self.hwnd, colorref(self.bg), 0, LWA_COLORKEY);
            }
        }
        self.bg_pending = Some(c);
    }

    fn place(&mut self, force: bool) {
        let Some(r) = spot() else { return };
        if force || r.h != self.win_h || r.x != self.win_x || r.y != self.win_y {
            // The color key is the taskbar color; never sample it while a full-screen app covers the taskbar.
            if !fullscreen_app() {
                if let Some(c) = sample_pixel(r.x - 4, r.y + r.h / 2) {
                    self.bg = c;
                }
            }
            unsafe {
                SetLayeredWindowAttributes(self.hwnd, colorref(self.bg), 0, LWA_COLORKEY);
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    r.x,
                    r.y,
                    r.w,
                    r.h,
                    SWP_NOACTIVATE,
                );
            }
            self.win_x = r.x;
            self.win_y = r.y;
            self.win_h = r.h;
            self.sc.height = r.h;
            self.buf.ensure_size(WIN_W, r.h);
        }
    }

    fn frame(&mut self) {
        let t = self.clock.elapsed().as_secs_f64();
        let dt = (t - self.last_tick).min(0.1).max(0.0);
        self.last_tick = t;

        let mut pt = unsafe { std::mem::zeroed() };
        unsafe {
            GetCursorPos(&mut pt);
        }
        let lx = (pt.x - self.win_x) as f32;
        let ly = (pt.y - self.win_y) as f32;
        self.sc.has_mouse =
            ly > -170.0 && ly < (self.win_h + 5) as f32 && lx > -120.0 && lx < (WIN_W + 40) as f32;
        self.sc.mouse_x = lx;
        self.sc.mouse_y = ly;
        self.sc.hover = self.sc.mascot_rect().contains(lx as i32, ly as i32);
        let wait_tip = self.sc.hover && self.sc.state=="wait";
        if wait_tip != self.wait_tip_active {
            self.wait_tip_active = wait_tip;
            self.update_tip();
        }

        let over_cards = lx >= (WIN_W - self.sc.panel()) as f32
            && lx < WIN_W as f32
            && ly >= 0.0
            && ly < self.win_h as f32;
        if over_cards {
            self.sc.show_extra(1.2);
        }
        self.was_over_cards = over_cards;

        // Clicks go through everything except the mascot and the cards. Windows' color-key hit testing is not
        // reliable (the empty part could still swallow clicks meant for the taskbar), so switch WS_EX_TRANSPARENT.
        let solid = over_cards || self.sc.hover;
        if solid != self.solid {
            self.solid = solid;
            unsafe {
                let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
                let tr = WS_EX_TRANSPARENT as isize;
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, if solid { ex & !tr } else { ex | tr });
            }
        }

        self.sc.step(dt);
        let calm = self.sc.calm();
        self.set_anim_timer(if calm { 110 } else { 40 });
        if calm && !self.was_calm {
            trim_working_set();
        }
        self.was_calm = calm;

        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
        }
    }

    fn watch(&mut self) {
        if lang::load() {
            self.update_tip();
        }
        let now_secs = self.clock.elapsed().as_secs_f64();
        let auto_focus = deep_work_step(
            &mut self.deep_work,
            now_secs,
            idle_seconds(),
            foreground_pid(self.hwnd),
        );
        let want_focus = match self.focus_setting {
            FocusSetting::Auto => auto_focus,
            FocusSetting::On => true,
            FocusSetting::Off => false,
        };
        if want_focus != self.sc.focus {
            self.sc.set_focus(want_focus);
            if want_focus && !self.was_over_cards {
                self.sc.extra_until = 0.0;
            }
            self.update_tip();
        }
        let fullscreen = fullscreen_app();
        if fullscreen || spot().is_none() {
            if self.visible {
                self.visible = false;
                unsafe {
                    ShowWindow(self.hwnd, SW_HIDE);
                }
                self.set_anim_timer(0);
                trim_working_set();
            }
        } else {
            if !self.visible {
                self.visible = true;
                unsafe {
                    ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                }
                self.set_anim_timer(if self.sc.calm() { 110 } else { 40 });
            }
            self.place(false);
            self.recheck_bg();
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE,
                );
            }
        }

        if !fullscreen {self.sync_accounts(false);}
        self.read_states();

        let now = Instant::now();
        if self.claude_active {
            self.claude_used = Some(now);
        }
        if self
            .last_proc_scan
            .is_none_or(|t| t.elapsed().as_secs_f64() >= 5.0)
        {
            self.last_proc_scan = Some(now);
            if !self.extra_refreshing && running_any(&["agy", "Antigravity"]) {
                self.other_used = Some(now);
            }
        }

        if !self.refreshing {
            if let Ok(m) = fs::metadata(self.dir.join("usage.json")).and_then(|m| m.modified()) {
                if self.usage_seen != Some(m) {
                    self.probe_failed=false;
                    self.claude_fails=0;
                    self.apply_quota();
                    self.update_tip();
                }
            }
        }

        if !fullscreen {
            self.warn_quota();
        }

        // Automatic reads never lag a game or heavy work; the normal conditions fire again later.
        if fullscreen {
            return;
        }
        let ram = free_ram();

        let age = self
            .last_quota
            .map_or(1e9, |t| t.elapsed().as_secs_f64() / 60.0);
        let fresh = self.sc.q.as_ref().map_or(1e9, |q| q.age());
        let claude_after = match (self.claude_used, self.last_quota) {
            (Some(u), Some(q)) => u > q,
            (Some(_), None) => true,
            _ => false,
        };
        // last_quota None = the startup read was deferred
        let signed_in = self.claude_stuck == 3 && login_file_time() != self.login_seen;
        let need_claude = self.last_quota.is_none()
            || signed_in
            || (!hold_read(fullscreen, ram, age)
                && age >= retry_wait(self.claude_fails, self.claude_stuck != 0)
                && match self.sc.q.as_ref() {
                    _ if self.claude_fails > 0 => true,
                    None => age > 5.0,
                    Some(q) => {
                        (claude_after && age > 5.0 && fresh > 300.0)
                            || (self.sc.state == "done" && self.claude_active && age > 1.5 && fresh > 90.0)
                            || (q.reset_since() && age > 2.0)
                            || (age > 60.0 && fresh > 3600.0)
                    }
                });
        if need_claude {
            self.refresh_quota();
        }

        let eage = self
            .last_extra
            .map_or(1e9, |t| t.elapsed().as_secs_f64() / 60.0);
        let other_after = match (self.other_used, self.last_extra) {
            (Some(u), Some(e)) => u > e,
            (Some(_), None) => true,
            _ => false,
        };
        let extra_reset = self
            .sc
            .extra
            .as_ref()
            .is_some_and(|q| q.reset_since());
        if !hold_read(fullscreen, ram, eage)
            && eage >= retry_wait(self.extra_fails, self.agy_out)
            && (self.extra_fails > 0 || (other_after && eage > 3.0) || (extra_reset && eage > 2.0) || eage > 60.0)
        {
            self.refresh_extras();
        }
    }

    fn sync_accounts(&mut self,force:bool){
        let profiles_due=force||self.last_profile_scan.is_none_or(|x|x.elapsed().as_secs()>=30);
        if profiles_due{
            self.last_profile_scan=Some(Instant::now());
            self.claude_profiles=fs::read_dir(self.dir.join("profiles")).into_iter().flatten().flatten()
                .filter(|e|e.file_type().is_ok_and(|x|x.is_dir()))
                .filter_map(|e|Some((e.file_name().to_str()?.strip_prefix("claude-")?.to_owned(),e.path()))).take(32).collect();
            self.claude_profiles.sort();
        }
        if self.accounts.tick(force)||profiles_due{
            let a=self.accounts.selected();
            self.sc.pin=self.accounts.pinned;
            let index=self.accounts.rows.iter().position(|x|Some(x)==a).unwrap_or(0);
            self.sc.profiles.clear();
            if a.is_some() {
                let start = (index / 3 * 3).min(self.accounts.rows.len().saturating_sub(3));
                self.sc.selected = index - start;
                for row in self.accounts.rows.iter().skip(start).take(3) {
                    self.sc.profiles.push((row.name.clone(), row.quota()));
                }
            }
            let next=a.map(|x|x.quota());
            if let (Some(old),Some(new))=(&self.sc.codex,&next){
                if !self.sc.focus&&(old.su!=new.su||old.wu!=new.wu){self.sc.show_extra(8.)}
            }
            self.sc.codex=next;
            self.update_tip();
        }
    }

    fn read_states(&mut self) {
        let mut best: Option<String> = None;
        let mut best_det = String::new();
        let mut best_at: i64 = 0;
        let mut best_hwnd: usize = 0;
        let mut newest: i64 = 0;
        let mut working: i32 = 0;
        let now = now_unix_secs();

        self.waits.clear();
        for (name,root) in std::iter::once(("",&self.dir)).chain(self.claude_profiles.iter().map(|(n,p)|(n.as_str(),p))){
        let state_dir = root.join("state");
        if let Ok(entries) = fs::read_dir(&state_dir) {
            for ent in entries.flatten() {
                let p = ent.path();
                if p.extension().and_then(|e| e.to_str()) != Some("txt") {
                    continue;
                }
                let Ok(bytes) = fs::read(&p) else { continue };
                let text = strip_bom_utf8(&bytes);
                let parts: Vec<&str> = text.trim().split('|').collect();
                if parts.len() < 3 {
                    continue;
                }
                let st_name = parts[0].trim();
                let det = parts[1].trim();
                let at: i64 = parts[2].trim().parse().unwrap_or(0);
                let hwnd_val: usize = parts
                    .get(3)
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(0);
                let age = now - at;
                if age > 86_400 {
                    let _ = fs::remove_file(&p);
                    continue;
                }
                let valid=hwnd_val!=0 && unsafe{IsWindow(hwnd_val as HWND)!=0};
                let live = live_state(st_name,age,valid);
                if st_name=="wait"{
                    let id=p.file_stem().unwrap_or_default().to_string_lossy().chars().take(8).collect::<String>();
                    self.waits.push((format!("Claude {name} · {id}"),if valid{hwnd_val}else{0},at));
                }
                if live {
                    working += 1;
                }
                let rank = if !live {
                    0
                } else if st_name == "wait" {
                    3
                } else if st_name == "tool" {
                    2
                } else {
                    1
                };
                let best_rank = match best.as_deref() {
                    None => -1,
                    Some("wait") => 3,
                    Some("tool") => 2,
                    Some("think") => 1,
                    _ => 0,
                };
                if rank > best_rank || (rank == best_rank && at > best_at) {
                    best = Some(if live {
                        st_name.to_string()
                    } else {
                        "rest".to_string()
                    });
                    best_det = det.to_string();
                    best_at = at;
                    best_hwnd = hwnd_val;
                }
                if at > newest {
                    newest = at;
                }
            }
        }

        }
        self.waits.sort_by_key(|w|w.2);
        let claude_at=newest;
        self.claude_active=working>0 || (newest>0 && now-newest<5);
        let mut cx=0;
        for a in &self.accounts.rows{
            cx+=a.active as i32;
            if a.done>newest {newest=a.done;if best.is_none(){best=Some("rest".into())}}
        }
        let agy_at = self.accounts.agy;
        let agy = agy_at>0 && (0..20).contains(&(now-agy_at));
        let cx_at = self.accounts.rows.iter().map(|a|a.recent).max().unwrap_or(0);
        let available = [true,self.sc.extra.is_some(),self.sc.codex.is_some()];
        self.sc.cast.observe(self.sc.t,now,[claude_at,agy_at,cx_at],
            [working as usize,agy as usize,cx as usize],available,best.as_deref()==Some("wait"));
        if self.sc.cast.lead!=0 && (cx>0 || agy) {
            best=Some("tool".into());
            best_det=if self.sc.cast.lead==2 {"@codex"} else {"@agy"}.into();
        }
        if agy_at>newest && best.is_none(){best=Some("rest".into());}
        newest=newest.max(agy_at);
        working+=cx+agy as i32;
        let since = (now - newest) as f64;
        let t = self.clock.elapsed().as_secs_f64();
        let mut next = if let Some(ref b) = best {
            if b != "rest" {
                b.as_str()
            } else if newest == 0 {
                "sleep"
            } else if since < 5.0 {
                "done"
            } else if since < 180.0 {
                "idle"
            } else {
                "sleep"
            }
        } else {
            "sleep"
        };
        if newest == 0 && best.as_deref().is_none_or(|b| b == "rest") {
            next = "sleep";
        }
        if next == "done" && self.sc.state != "done" {
            self.done_at = t;
        }
        if self.sc.state == "done"
            && t - self.done_at < 3.5
            && (next == "idle" || next == "done")
        {
            next = "done";
        }
        self.wait_hwnd = if next == "wait" { best_hwnd } else { 0 };
        self.sc.busy = working;
        self.sc.set_state(next, &best_det);
        if self.wait_tip_active && !self.has_wait_target() {
            self.wait_tip_active = false;
            self.update_tip();
        }
    }

    fn apply_quota(&mut self) {
        self.usage_seen = fs::metadata(self.dir.join("usage.json"))
            .and_then(|m| m.modified())
            .ok();
        let old = self.sc.q.clone();
        let Some(nq) = Quota::load(&self.dir) else {
            return;
        };
        if !self.sc.focus {
            if let Some(ref o) = old {
                if nq.wu>=100 { self.compare(0,Some(o),Some(&nq)); } else if nq.su + 30 < o.su {
                    self.sc.confetti();
                    self.sc
                        .say_text(lang::t("Quota reset!", "Kota yenilendi!"), 4.0);
                } else {
                    self.compare(0, Some(o), Some(&nq));
                }
            }
        }
        self.sc.q = Some(nq);
    }

    /// Tells once per Claude window that it is nearly used up (and which tool has room), or that it will end
    /// early at this pace. Waits for a quiet moment, so focus mode or a game only delays it.
    fn warn_quota(&mut self) {
        if self.sc.focus || self.sc.say.is_some() || matches!(self.sc.state.as_str(), "wait" | "sleep") {
            return;
        }
        let Some(q) = self.sc.q.as_ref().filter(|q| q.age() < 1200.0) else { return };
        let mut msg = None;
        for row in [1, 0] {
            let Some(news) = quota_news(q, row, self.warned[row]) else { continue };
            self.warned[row] = news;
            if msg.is_some() {
                continue;
            }
            msg = Some(if news.1 == 2 {
                let used = if row == 0 { q.su } else { q.wu };
                let mut s = format!("Claude {}", left_label(100 - used));
                let codex = self.accounts.rows.iter().filter_map(|a| a.quota().left()).max();
                let gemini = self.sc.extra.as_ref().and_then(|q| q.left());
                let best = [("Codex", codex), ("Gemini", gemini)].into_iter().filter_map(|(n, l)| Some((n, l?)));
                if let Some((name, left)) = best.max_by_key(|x| x.1).filter(|x| x.1 >= 20) {
                    s.push_str(&format!(" · {} {}", name, lang::pct(left)));
                }
                s
            } else {
                pace_text(q.runs_out(row).unwrap_or(news.0), row)
            });
        }
        if let Some(m) = msg {
            self.sc.say_text(&m, 8.0);
        }
    }

    fn compare(&mut self, card: usize, old: Option<&Quota>, nq: Option<&Quota>) {
        let (Some(o), Some(n)) = (old, nq) else { return };
        if o.su >= 0 && n.su >= 0 && n.su != o.su {
            self.sc.drop_badge(card, 0, n.su - o.su);
        }
        if o.wu >= 0 && n.wu >= 0 && n.wu != o.wu {
            self.sc.drop_badge(card, 1, n.wu - o.wu);
        }
    }

    fn refresh_quota(&mut self) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        self.sc.refreshing = true;
        self.last_quota = Some(Instant::now());
        let dir = self.dir.clone();
        let hwnd_raw = self.hwnd as isize;
        thread::spawn(move || {
            let snapshot=fs::read(dir.join("usage.json")).ok();
            let mut failed=true;
            if let Some(json) = readers::read_claude(&dir) {
                let _g = FILE_LOCK.lock();
                failed=!status::publish(&dir,json.as_bytes(),Some(&snapshot)) && fs::read(dir.join("usage.json")).ok()==snapshot;
            }
            unsafe {
                PostMessageW(hwnd_raw as HWND, WM_APP_QUOTA_DONE, failed as usize, 0);
            }
        });
    }

    fn refresh_extras(&mut self) {
        if self.extra_refreshing || !readers::has_agy() {
            return;
        }
        self.extra_refreshing = true;
        self.sc.extra_refreshing = true;
        self.last_extra = Some(Instant::now());
        let dir = self.dir.clone();
        let hwnd_raw = self.hwnd as isize;
        thread::spawn(move || {
            let o = readers::read_extras_json();
            if o.trim_start().starts_with('{') {
                let _g = FILE_LOCK.lock();
                let merged = quota::keep_good(&dir, &o);
                status::atomic_write(&dir.join("extras.json"), merged.as_bytes());
            }
            unsafe {
                PostMessageW(hwnd_raw as HWND, WM_APP_EXTRAS_DONE, 0, 0);
            }
        });
    }

    fn on_quota_done(&mut self) {
        self.apply_quota();
        self.refreshing = false;
        self.sc.refreshing = false;
        // A reading whose window has already ended does not help either: read again, with the same pauses
        let bad = self.probe_failed || self.sc.q.as_ref().is_some_and(|q| q.reset_since());
        self.claude_fails = if bad { self.claude_fails + 1 } else { 0 };
        let stuck = readers::CLAUDE_STUCK.load(Ordering::Relaxed);
        self.sc.trouble[0] = stuck;
        self.login_seen = login_file_time();
        if stuck != self.claude_stuck {
            self.claude_stuck = stuck;
            let msg = match stuck {
                1 => Some(lang::t(
                    "Claude Code needs setup, run claude once",
                    "Claude Code kurulum bekliyor, claude'u bir kez aç",
                )),
                2 => Some(lang::t(
                    "Claude Code doesn't trust this folder",
                    "Claude Code bu klasöre güvenmiyor",
                )),
                3 => Some(lang::t(
                    "Claude Code is logged out",
                    "Claude Code'da oturum kapalı",
                )),
                _ => None,
            };
            if let Some(m) = msg {
                self.sc.say_text(m, 6.0);
            }
        }
        self.update_tip();
    }

    fn stuck_tip(&self) -> Option<String> {
        match self.claude_stuck {
            1 => Some(
                lang::t(
                    "Quota read stuck on Claude Code's first-run setup. Open a terminal, run claude once and finish it.",
                    "Kota okuma Claude Code'un ilk kurulum ekranında takıldı. Terminalde claude'u bir kez açıp kurulumu bitir.",
                )
                .to_string(),
            ),
            2 => {
                let folder = readers::claude_cwd(&self.dir)
                    .unwrap_or_else(|| self.dir.to_string_lossy().into_owned());
                Some(if lang::is_tr() {
                    format!(
                        "Kota okuma takıldı: {} içinde claude'u bir kez açıp Yes de.",
                        folder
                    )
                } else {
                    format!(
                        "Quota read stuck: run claude once in {} and choose Yes.",
                        folder
                    )
                })
            }
            3 => Some(
                lang::t(
                    "Quota read stuck: Claude Code is logged out. Run claude and /login.",
                    "Kota okuma takıldı: Claude Code'da oturum kapalı. claude'u açıp /login yap.",
                )
                .to_string(),
            ),
            _ => None,
        }
    }

    fn on_extras_done(&mut self) {
        let nx = Quota::load_extras(&self.dir);
        let old = self.sc.extra.clone();
        self.compare(1, old.as_ref(), nx.as_ref());
        if nx.is_some() {
            self.sc.extra = nx;
        }
        self.extra_refreshing = false;
        self.sc.extra_refreshing = false;
        let json = fs::read_to_string(self.dir.join("extras.json")).unwrap_or_default();
        let out = json.contains("\"last_error\":\"login\"");
        let bad = json.contains("\"last_error\":")
            || json.contains("\"ok\":false")
            || self.sc.extra.as_ref().is_some_and(|q| q.reset_since());
        self.extra_fails = if bad { self.extra_fails + 1 } else { 0 };
        self.sc.trouble[1] = if out { 3 } else { 0 };
        if out && !self.agy_out {
            self.sc.say_text(
                lang::t(
                    "Antigravity is signed out, run agy once",
                    "Antigravity'de oturum kapalı, agy'yi bir kez aç",
                ),
                6.0,
            );
        }
        self.agy_out = out;
        self.update_tip();
    }

    fn update_tip(&self) {
        if self.tooltip.is_null() {
            return;
        }
        let text = if self.wait_tip_active && (self.waits.len()>1 || !self.has_wait_target()){
            format!("{} ({})",lang::t("Click to see pending approvals","Bekleyen izinler için tıkla"),self.waits.len())
        }else if self.wait_tip_active {
            lang::t(
                "Click to open the waiting session",
                "Bekleyen oturumu açmak için tıkla",
            )
            .to_string()
        } else {
            // Same order as the cards, from the right: Claude, Codex, Gemini
            let mut lines: Vec<String> = Vec::new();
            match &self.sc.q {
                Some(q) => lines.extend(quota_lines("Claude", q)),
                None if self.claude_stuck == 0 => {
                    lines.push(lang::t("Claude: quota could not be read", "Claude: kota okunamadı").into())
                }
                None => {}
            }
            if let Some(tip) = self.stuck_tip() {
                lines.push(format!("    {}", tip));
            } else if self.probe_failed && self.sc.q.is_some() {
                lines.push(format!("    {}", lang::t("Last refresh failed, trying again soon", "Son yenileme olmadı, birazdan yine denenecek")));
            }
            for (n, path) in &self.claude_profiles {
                if let Some(q) = Quota::load(path) {
                    lines.extend(quota_lines(&format!("Claude · {}", n), &q));
                }
            }
            for a in &self.accounts.rows {
                let mark = if self.accounts.selected().is_some_and(|s| s.name == a.name) { "●" } else { "○" };
                lines.extend(quota_lines(&format!("{} Codex · {}", mark, a.name), &a.quota()));
            }
            if let Some(q) = &self.sc.extra {
                lines.extend(quota_lines("Gemini (Antigravity)", q));
                if let Some(pool) = &q.pool {
                    lines.extend(quota_lines(lang::t("    Antigravity Claude/GPT pool", "    Antigravity Claude/GPT havuzu"), pool));
                }
            }
            if self.sc.focus {
                let focus_line = match self.focus_setting {
                    FocusSetting::On => lang::t("Focus mode", "Odak modu"),
                    _ => lang::t("Deep work, keeping quiet", "Derin çalışma, sessizim"),
                };
                lines.push(focus_line.to_string());
            }
            lines.push(
                lang::t(
                    "Click the pet · Hover the quota: see all · Click it: refresh all",
                    "Maskotu sev · Kotanın üstüne gel: hepsini gör · Tıkla: hepsini yenile",
                )
                .to_string(),
            );
            lines.join("\r\n")
        };
        let mut wtext = to_wide(&text);
        let mut ti: TTTOOLINFOW = unsafe { std::mem::zeroed() };
        ti.cbSize = self.tip_cb_size;
        ti.uFlags = TTF_IDISHWND | TTF_SUBCLASS;
        ti.hwnd = self.hwnd;
        ti.uId = self.hwnd as usize;
        ti.lpszText = wtext.as_mut_ptr();
        unsafe {
            SendMessageW(
                self.tooltip,
                TTM_UPDATETIPTEXTW,
                0,
                &ti as *const TTTOOLINFOW as LPARAM,
            );
        }
    }

    fn show_context_menu(&mut self) {
        unsafe {
            let menu = CreatePopupMenu();
            let focus_sub = CreatePopupMenu();
            let lang_sub = CreatePopupMenu();
            if menu.is_null() || focus_sub.is_null() || lang_sub.is_null() {
                if !menu.is_null() {
                    DestroyMenu(menu);
                }
                if !focus_sub.is_null() {
                    DestroyMenu(focus_sub);
                }
                if !lang_sub.is_null() {
                    DestroyMenu(lang_sub);
                }
                return;
            }
            let tr = lang::is_tr();
            let auto = auto_start_get();
            // The timers keep running while the menu is open: act on the lists the user saw
            let shown_waits = self.waits.clone();
            let shown_rows: Vec<String> = self.accounts.rows.iter().map(|a| a.name.clone()).collect();
            let providers=CreatePopupMenu();
            if !providers.is_null() {
                let labels=[lang::t("Auto · recent activity","Otomatik · son yoğun kullanım"),"Claude","Antigravity","Codex"];
                for (i,label) in labels.iter().enumerate() {
                    let checked=self.sc.cast.fixed.map_or(0,|v|v+1)==i;
                    AppendMenuW(providers,MF_STRING | if checked {MF_CHECKED} else {0},2200+i,to_wide(label).as_ptr());
                }
                AppendMenuW(menu,MF_POPUP,providers as usize,to_wide(lang::t("Primary quota","Ana kota")).as_ptr());
            }
            let cx=CreatePopupMenu();
            if !cx.is_null(){
                let item=|id:usize,label:&str,selected:bool|{
                    AppendMenuW(cx,MF_STRING|if selected{MF_CHECKED}else{0},id,to_wide(&label.replace('&',"&&")).as_ptr());
                };
                item(2000,lang::t("Auto · latest active profile","Otomatik · son etkin profil"),self.accounts.mode=="*");
                for (i,a) in self.accounts.rows.iter().enumerate(){
                    item(2100+i,&a.summary(),self.accounts.mode==format!("+{}",a.name));
                }
                item(2001,lang::t("Pin Codex card","Codex kartını sabitle"),self.accounts.pinned);
                item(2002,lang::t("Off · stop reading logs","Kapalı · kayıt okumayı durdur"),self.accounts.mode=="-");
                AppendMenuW(menu,MF_POPUP,cx as usize,to_wide(lang::t("Codex profiles","Codex profilleri")).as_ptr());
            }
            if !self.waits.is_empty(){
                let sub=CreatePopupMenu();
                if !sub.is_null(){
                    for (i,(label,target,at)) in self.waits.iter().take(100).enumerate(){
                        let flags=if *target==0{windows_sys::Win32::UI::WindowsAndMessaging::MF_GRAYED}else{0};
                        let age=(now_unix_secs()-at).max(0)/60;
                        let suffix=if *target==0{lang::t(" · unverified"," · doğrulanamadı")}else{""};
                        AppendMenuW(sub,MF_STRING|flags,3000+i,to_wide(&format!("{label} · {age}m{suffix}")).as_ptr());
                    }
                    AppendMenuW(menu,MF_POPUP,sub as usize,to_wide(&format!("{} ({})",lang::t("Pending approvals","Bekleyen izinler"),self.waits.len())).as_ptr());
                }
            }

            AppendMenuW(
                focus_sub,
                MF_STRING,
                IDM_FOCUS_AUTO as usize,
                to_wide(lang::t("Auto", "Otomatik")).as_ptr(),
            );
            AppendMenuW(
                focus_sub,
                MF_STRING,
                IDM_FOCUS_ON as usize,
                to_wide(lang::t("On", "Açık")).as_ptr(),
            );
            AppendMenuW(
                focus_sub,
                MF_STRING,
                IDM_FOCUS_OFF as usize,
                to_wide(lang::t("Off", "Kapalı")).as_ptr(),
            );
            let checked_focus = match self.focus_setting {
                FocusSetting::Auto => IDM_FOCUS_AUTO,
                FocusSetting::On => IDM_FOCUS_ON,
                FocusSetting::Off => IDM_FOCUS_OFF,
            };
            CheckMenuRadioItem(
                focus_sub,
                IDM_FOCUS_AUTO,
                IDM_FOCUS_OFF,
                checked_focus,
                MF_BYCOMMAND,
            );

            AppendMenuW(
                lang_sub,
                MF_STRING | if !tr { MF_CHECKED } else { MF_UNCHECKED },
                IDM_LANG_EN as usize,
                to_wide("English").as_ptr(),
            );
            AppendMenuW(
                lang_sub,
                MF_STRING | if tr { MF_CHECKED } else { MF_UNCHECKED },
                IDM_LANG_TR as usize,
                to_wide("Türkçe").as_ptr(),
            );

            AppendMenuW(
                menu,
                MF_STRING,
                IDM_REFRESH as usize,
                to_wide(lang::t("Refresh quotas", "Kotaları yenile")).as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_STRING,
                IDM_TEA as usize,
                to_wide(lang::t("Tea break", "Çay molası ver")).as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_POPUP,
                focus_sub as usize,
                to_wide(lang::t("Focus mode", "Odak modu")).as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_STRING | if auto { MF_CHECKED } else { MF_UNCHECKED },
                IDM_AUTOSTART as usize,
                to_wide(lang::t("Start with Windows", "Windows açılınca başlat")).as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_POPUP,
                lang_sub as usize,
                to_wide(lang::t("Language", "Dil")).as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_STRING,
                IDM_QUIT as usize,
                to_wide(lang::t("Quit", "Çıkış")).as_ptr(),
            );

            let mut pt = std::mem::zeroed();
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                null(),
            ) as u32;
            DestroyMenu(menu);

            match cmd {
                2200..=2203=>{
                    self.sc.cast.fixed=(cmd as usize).checked_sub(2201);
                    let value=self.sc.cast.fixed.map_or("auto".to_owned(),|i|i.to_string());
                    let _=status::atomic_write(&self.dir.join("provider.txt"),value.as_bytes());
                    self.read_states();
                    self.sc.show_extra(3.);
                }
                2000..=2002|2100..=2131=>{
                    match cmd{
                        2000=>self.accounts.mode="*".into(),
                        2001=>{self.accounts.pinned=!self.accounts.pinned;if self.accounts.mode=="-"{self.accounts.mode="*".into()}},
                        2002=>self.accounts.mode="-".into(),
                        _=>if let Some(name)=shown_rows.get((cmd-2100) as usize){self.accounts.mode=format!("+{name}")}
                    }
                    self.accounts.save(&self.dir);
                    self.sync_accounts(true);
                    self.sc.show_extra(8.);
                }
                3000..=3099=>{
                    if let Some((_,target,_))=shown_waits.get((cmd-3000) as usize){
                        let hwnd=*target as HWND;
                        if IsWindow(hwnd)!=0{if IsIconic(hwnd)!=0{ShowWindow(hwnd,SW_RESTORE);}SetForegroundWindow(hwnd);}
                    }
                }
                IDM_REFRESH => {
                    self.sync_accounts(true);
                    self.refresh_quota();
                    self.refresh_extras();
                }
                IDM_TEA => {
                    if !self.sc.focus {
                        self.sc.force_act("tea", 12.0);
                    }
                }
                IDM_FOCUS_AUTO | IDM_FOCUS_ON | IDM_FOCUS_OFF => {
                    let next_setting = match cmd {
                        IDM_FOCUS_ON => FocusSetting::On,
                        IDM_FOCUS_OFF => FocusSetting::Off,
                        _ => FocusSetting::Auto,
                    };
                    self.focus_setting = next_setting;
                    focus_setting_set(next_setting);
                    let want_focus = match next_setting {
                        FocusSetting::Auto => self.deep_work.focus,
                        FocusSetting::On => true,
                        FocusSetting::Off => false,
                    };
                    self.sc.set_focus(want_focus);
                    if want_focus && !self.was_over_cards {
                        self.sc.extra_until = 0.0;
                    }
                    self.update_tip();
                }
                IDM_AUTOSTART => auto_start_set(!auto),
                IDM_LANG_EN => {
                    lang::save(false);
                    if let Some(x) = Quota::load_extras(&self.dir) {
                        self.sc.extra = Some(x);
                    }
                    self.update_tip();
                }
                IDM_LANG_TR => {
                    lang::save(true);
                    if let Some(x) = Quota::load_extras(&self.dir) {
                        self.sc.extra = Some(x);
                    }
                    self.update_tip();
                }
                IDM_QUIT => {
                    DestroyWindow(self.hwnd);
                }
                _ => {}
            }
        }
    }

    fn on_left_click(&mut self, x: i32, y: i32) {
        if let Some(i) = self.sc.profile_at(x) {
            let mode = format!("+{}", self.sc.profiles[i].0);
            self.accounts.mode = if self.accounts.mode == mode { "*".into() } else { mode };
            self.accounts.save(&self.dir);
            self.sync_accounts(true);
            return;
        }
        if x > WIN_W - self.sc.panel() {
            self.sync_accounts(true);
            self.refresh_quota();
            self.refresh_extras();
            self.sc.show_extra(10.0);
        } else if self.sc.mascot_rect().contains(x, y) {
            if (self.waits.len()>1||!self.has_wait_target()) && self.sc.state=="wait"{
                self.show_context_menu();
            }else if self.has_wait_target() {
                let target = self.wait_hwnd as HWND;
                unsafe {
                    if IsIconic(target) != 0 {
                        ShowWindow(target, SW_RESTORE);
                    }
                    SetForegroundWindow(target);
                }
            } else {
                self.sc.pet();
            }
        } else {
            self.sc.walk_to(x as f32);
        }
    }

    fn on_paint(&mut self) {
        unsafe {
            let mut ps = std::mem::zeroed();
            let hdc = BeginPaint(self.hwnd, &mut ps);
            if !self.buf.graphics.is_null() {
                draw_scene(self.buf.graphics, &mut self.sc, self.bg, &self.res);
                BitBlt(
                    hdc,
                    0,
                    0,
                    WIN_W,
                    self.win_h,
                    self.buf.mem_dc,
                    0,
                    0,
                    SRCCOPY,
                );
            }
            EndPaint(self.hwnd, &ps);
        }
    }
}

impl Drop for AppState {
    fn drop(&mut self) {
        unsafe {
            if !self.hook.is_null() {
                UnhookWinEvent(self.hook);
            }
            if !self.tooltip.is_null() {
                DestroyWindow(self.tooltip);
            }
        }
    }
}

fn create_tooltip(owner: HWND) -> (HWND, u32) {
    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_WIN95_CLASSES | ICC_TAB_CLASSES,
        };
        InitCommonControlsEx(&icc);
        let hinst = GetModuleHandleW(null());
        let tt = CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            null(),
            WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            owner,
            null_mut(),
            hinst,
            null(),
        );
        if tt.is_null() {
            return (null_mut(), 0);
        }
        SendMessageW(tt, TTM_SETMAXTIPWIDTH, 0, 1000);

        let full_size = size_of::<TTTOOLINFOW>() as u32;
        let v1_size = (size_of::<TTTOOLINFOW>() - size_of::<*mut c_void>()) as u32;
        let mut empty = to_wide("");
        let mut ti: TTTOOLINFOW = std::mem::zeroed();
        ti.cbSize = full_size;
        ti.uFlags = TTF_IDISHWND | TTF_SUBCLASS;
        ti.hwnd = owner;
        ti.uId = owner as usize;
        ti.lpszText = empty.as_mut_ptr();
        if SendMessageW(tt, TTM_ADDTOOLW, 0, &ti as *const TTTOOLINFOW as LPARAM) != 0 {
            return (tt, full_size);
        }
        ti.cbSize = v1_size;
        SendMessageW(tt, TTM_ADDTOOLW, 0, &ti as *const TTTOOLINFOW as LPARAM);
        (tt, v1_size)
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    if !ptr.is_null() {
        let app = &mut *ptr;
        match msg {
            WM_TIMER => {
                if wparam == TIMER_ANIM {
                    app.frame();
                } else if wparam == TIMER_WATCH {
                    app.watch();
                }
                return 0;
            }
            WM_PAINT => {
                app.on_paint();
                return 0;
            }
            WM_ERASEBKGND => return 1,
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
            WM_SETCURSOR => {
                if (lparam & 0xFFFF) as u32 == HTCLIENT {
                    let mut pt = std::mem::zeroed();
                    GetCursorPos(&mut pt);
                    let lx = pt.x - app.win_x;
                    let ly = pt.y - app.win_y;
                    let cur = if app.has_wait_target() && app.sc.mascot_rect().contains(lx, ly) {
                        app.cur_hand
                    } else {
                        app.cur_arrow
                    };
                    SetCursor(cur);
                    return 1;
                }
            }
            WM_LBUTTONUP => {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                app.on_left_click(x, y);
                return 0;
            }
            WM_RBUTTONUP | WM_CONTEXTMENU => {
                app.show_context_menu();
                return 0;
            }
            WM_APP_QUOTA_DONE => {
                app.probe_failed=wparam!=0;
                app.on_quota_done();
                return 0;
            }
            WM_APP_EXTRAS_DONE => {
                app.on_extras_done();
                return 0;
            }
            WM_DESTROY => {
                MAIN_HWND.store(0, Ordering::Relaxed);
                KillTimer(hwnd, TIMER_ANIM);
                KillTimer(hwnd, TIMER_WATCH);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
                PostQuitMessage(0);
                return 0;
            }
            _ => {}
        }
    } else if msg == WM_ERASEBKGND {
        return 1;
    } else if msg == WM_MOUSEACTIVATE {
        return MA_NOACTIVATE as isize;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

pub fn run(dir: PathBuf) -> i32 {
    let _gdip = GdipGuard::start();
    unsafe {
        let hinst = GetModuleHandleW(null());
        let cls_name = to_wide("PerchWindow");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: cls_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let title = to_wide("Perch");
        let ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED;
        let hwnd = CreateWindowExW(
            ex_style,
            cls_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            WIN_W,
            40,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            return 1;
        }
        MAIN_HWND.store(hwnd as isize, Ordering::Relaxed);

        let app = Box::new(AppState::new(hwnd, dir));
        let raw = Box::into_raw(app);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);
        (*raw).startup();

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_reads_retry_soon_then_calm_down() {
        let w: Vec<f64> = (0..6).map(|n| retry_wait(n, false)).collect();
        assert_eq!(w, [0.0, 2.0, 5.0, 15.0, 60.0, 60.0]);
        assert_eq!(retry_wait(1, true), 60.0);
        assert_eq!(retry_wait(0, true), 0.0);
    }

    #[test]
    fn quota_news_is_told_once_per_window() {
        let now = crate::time_util::now_unix_secs();
        let q = |su: i32, mins: i64| Quota {
            su,
            wu: 5,
            sr: crate::time_util::format_local_reset(now + mins * 60, false),
            wr: String::new(),
            at: now,
            pool: None,
        };
        assert_eq!(quota_news(&q(20, 200), 0, (0, 0)), None);
        let pace = quota_news(&q(60, 200), 0, (0, 0)).unwrap();
        assert_eq!(pace.1, 1);
        assert_eq!(quota_news(&q(65, 198), 0, pace), None); // same window
        let low = quota_news(&q(92, 190), 0, pace).unwrap();
        assert_eq!(low.1, 2);
        assert_eq!(quota_news(&q(95, 185), 0, low), None);
        assert_eq!(quota_news(&q(60, 185), 0, low), None); // never back to the milder one
        assert!(quota_news(&q(91, 290), 0, low).is_some()); // the next window
        assert_eq!(quota_news(&q(95, 100), 1, (0, 0)), None); // no reset known for the week
    }

    #[test]
    fn low_ram_slows_reads_but_never_stops_them() {
        const GB: u64 = 1024 * 1024 * 1024;
        // A full-screen app always wins
        assert!(hold_read(true, 8 * GB, 1e9));
        assert!(!hold_read(false, 8 * GB, 0.0));
        assert!(!hold_read(false, MIN_FREE_RAM, 0.0));
        assert!(hold_read(false, MIN_FREE_RAM - 1, 14.9));
        assert!(!hold_read(false, MIN_FREE_RAM - 1, 15.0));
        // Nothing read yet: the first read does not wait for memory
        assert!(!hold_read(false, 0, 1e9));
    }

    #[test]
    fn turns_on_after_20_min_active_and_10_min_same_pid() {
        let mut st = DeepWorkState::default();
        // Start active on PID 100
        assert!(!deep_work_step(&mut st, 0.0, 0.0, Some(100)));
        // 10 min: same PID OK, active streak not yet 20 min
        assert!(!deep_work_step(&mut st, 600.0, 5.0, Some(100)));
        // 19m59s: still off
        assert!(!deep_work_step(&mut st, 1199.0, 10.0, Some(100)));
        // 20 min active + >= 10 min same PID: turns on
        assert!(deep_work_step(&mut st, 1200.0, 0.0, Some(100)));

        // Also check when active streak hits 20 min before same PID hits 10 min
        let mut st2 = DeepWorkState::default();
        assert!(!deep_work_step(&mut st2, 0.0, 0.0, Some(100)));
        // Switch to PID 200 at 15 min and stay > 30 s so PID 200 becomes primary at t=900
        assert!(!deep_work_step(&mut st2, 900.0, 0.0, Some(200)));
        assert!(!deep_work_step(&mut st2, 935.0, 0.0, Some(200)));
        // At 20 min active, only 5 min on PID 200 -> still off
        assert!(!deep_work_step(&mut st2, 1200.0, 0.0, Some(200)));
        // At 24m59s active, 9m59s on PID 200 -> still off
        assert!(!deep_work_step(&mut st2, 1499.0, 0.0, Some(200)));
        // At 25 min active, 10 min on PID 200 -> turns on
        assert!(deep_work_step(&mut st2, 1500.0, 0.0, Some(200)));
    }

    #[test]
    fn alt_tab_glance_does_not_reset_pid_streak() {
        let mut st = DeepWorkState::default();
        // Active from t=0 on PID 100, switch to PID 200 at t=600 (becomes primary at 630 with since=600)
        assert!(!deep_work_step(&mut st, 0.0, 0.0, Some(100)));
        assert!(!deep_work_step(&mut st, 600.0, 0.0, Some(200)));
        assert!(!deep_work_step(&mut st, 630.0, 0.0, Some(200)));
        // Quick alt-tab glance to PID 300 for 25 s (< 30 s) then back to PID 200
        assert!(!deep_work_step(&mut st, 1100.0, 0.0, Some(300)));
        assert!(!deep_work_step(&mut st, 1125.0, 0.0, Some(200)));
        // At t=1200 (20 min active, 10 min on PID 200 since t=600): turns on!
        assert!(deep_work_step(&mut st, 1200.0, 0.0, Some(200)));

        // Contrast: a 35 s switch (>= 30 s) DOES reset the PID streak
        let mut st2 = DeepWorkState::default();
        assert!(!deep_work_step(&mut st2, 0.0, 0.0, Some(100)));
        assert!(!deep_work_step(&mut st2, 600.0, 0.0, Some(200)));
        assert!(!deep_work_step(&mut st2, 630.0, 0.0, Some(200)));
        assert!(!deep_work_step(&mut st2, 1100.0, 0.0, Some(300)));
        assert!(!deep_work_step(&mut st2, 1135.0, 0.0, Some(200)));
        assert!(!deep_work_step(&mut st2, 1200.0, 0.0, Some(200)));
    }

    #[test]
    fn idle_2_min_turns_off_focus() {
        let mut st = DeepWorkState::default();
        assert!(!deep_work_step(&mut st, 0.0, 0.0, Some(100)));
        assert!(deep_work_step(&mut st, 1200.0, 0.0, Some(100)));

        // Idle 60 s breaks active streak, but focus stays on until 120 s idle
        assert!(deep_work_step(&mut st, 1260.0, 60.0, Some(100)));
        assert!(deep_work_step(&mut st, 1319.0, 119.0, Some(100)));
        // Idle 120 s turns focus off
        assert!(!deep_work_step(&mut st, 1320.0, 120.0, Some(100)));
        // Returning immediately does not turn focus back on until a new 20 min streak
        assert!(!deep_work_step(&mut st, 1325.0, 0.0, Some(100)));
        assert!(!deep_work_step(&mut st, 2524.0, 0.0, Some(100)));
        assert!(deep_work_step(&mut st, 2525.0, 0.0, Some(100)));
    }

    #[test]
    fn app_switch_for_60_secs_turns_off_focus() {
        let mut st = DeepWorkState::default();
        assert!(!deep_work_step(&mut st, 0.0, 0.0, Some(100)));
        assert!(deep_work_step(&mut st, 1200.0, 0.0, Some(100)));

        // Ignored foreground windows (Perch/taskbar/desktop -> None) do not turn focus off
        assert!(deep_work_step(&mut st, 1300.0, 0.0, None));

        // Glance away for 20 s and back keeps focus on
        assert!(deep_work_step(&mut st, 1350.0, 0.0, Some(200)));
        assert!(deep_work_step(&mut st, 1370.0, 0.0, Some(100)));

        // Switch to PID 200: stays on at 59 s, turns off at 60 s
        assert!(deep_work_step(&mut st, 1400.0, 0.0, Some(200)));
        assert!(deep_work_step(&mut st, 1459.0, 0.0, Some(200)));
        assert!(!deep_work_step(&mut st, 1460.0, 0.0, Some(200)));

        // Staying in PID 200 until 10 min from t=1400 re-enters focus (active streak still >= 20 min)
        assert!(!deep_work_step(&mut st, 1999.0, 0.0, Some(200)));
        assert!(deep_work_step(&mut st, 2000.0, 0.0, Some(200)));
    }
}

#[test]
fn wait_outlives_busy_timeout() {
    assert!(live_state("wait", 960, true));
    assert!(!live_state("wait", 960, false));
    assert!(!live_state("tool", 960, true));
    assert!(live_state("wait", 15, false));
}
