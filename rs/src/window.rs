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

/// True when an automatic quota read must wait: a full-screen app (game) is in front or RAM is tight.
fn defer_reads(fullscreen: bool, avail_bytes: u64) -> bool {
    fullscreen || avail_bytes < MIN_FREE_RAM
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
    wait_tip_active: bool,
    cur_arrow: HCURSOR,
    cur_hand: HCURSOR,
    focus_setting: FocusSetting,
    deep_work: DeepWorkState,
    claude_stuck: u8,
    // `at` of the reading a read was last started from: a failed read must not retry every 2 min
    reset_tried: Option<i64>,
    extra_reset_tried: Option<i64>,
    agy_out: bool,
}

impl AppState {
    fn new(hwnd: HWND, dir: PathBuf) -> Self {
        let seed = unsafe { GetTickCount() as i32 };
        let mut sc = Scene::new(WIN_W, seed);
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
            wait_tip_active: false,
            cur_arrow,
            cur_hand,
            focus_setting,
            deep_work,
            claude_stuck: 0,
            reset_tried: None,
            extra_reset_tried: None,
            agy_out: false,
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
        // Like every automatic read, the startup read waits for a game / heavy work to end
        // (watch() then reads soon after, see last_quota / last_extra).
        if !defer_reads(fullscreen_app(), free_ram()) {
            self.refresh_quota();
            self.refresh_extras();
        }
        self.update_tip();
        if !self.sc.focus {
            self.sc.greet();
            self.sc.show_extra(8.0);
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
        let wait_tip = self.sc.hover && self.has_wait_target();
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

        self.read_states();

        let now = Instant::now();
        if matches!(self.sc.state.as_str(), "think" | "tool" | "wait" | "done") {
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
                    self.apply_quota();
                    self.update_tip();
                }
            }
        }

        // Automatic reads never lag a game or heavy work; the normal conditions fire again later.
        if defer_reads(fullscreen, free_ram()) {
            return;
        }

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
        let need_claude = self.last_quota.is_none()
            || match self.sc.q.as_ref() {
                None => age > 5.0,
                Some(q) => {
                    (claude_after && age > 5.0 && fresh > 300.0)
                        || (self.sc.state == "done" && age > 1.5 && fresh > 90.0)
                        || (q.reset_since() && age > 2.0 && self.reset_tried != Some(q.at))
                        || (age > 60.0 && fresh > 3600.0)
                }
            };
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
            .is_some_and(|q| q.reset_since() && self.extra_reset_tried != Some(q.at));
        if (other_after && eage > 3.0) || (extra_reset && eage > 2.0) || eage > 60.0 {
            self.refresh_extras();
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

        let state_dir = self.dir.join("state");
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
                let live = matches!(st_name, "think" | "tool" | "wait") && age < 900;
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
                if nq.su + 30 < o.su {
                    self.sc.confetti();
                    self.sc
                        .say_text(lang::t("Quota reset!", "Kota yenilendi!"), 4.0);
                } else if nq.su >= 90 && o.su < 90 {
                    self.sc.say_text(
                        lang::t("Quota running low, go easy!", "Kota azaldı, idareli!"),
                        4.0,
                    );
                } else {
                    self.compare(0, Some(o), Some(&nq));
                }
            }
        }
        self.sc.q = Some(nq);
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
        self.reset_tried = self.sc.q.as_ref().map(|q| q.at);
        let dir = self.dir.clone();
        let hwnd_raw = self.hwnd as isize;
        thread::spawn(move || {
            if let Some(json) = readers::read_claude(&dir) {
                let _g = FILE_LOCK.lock();
                status::atomic_write(&dir.join("usage.json"), json.as_bytes());
            }
            unsafe {
                PostMessageW(hwnd_raw as HWND, WM_APP_QUOTA_DONE, 0, 0);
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
        self.extra_reset_tried = self.sc.extra.as_ref().map(|q| q.at);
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
        let stuck = readers::CLAUDE_STUCK.load(Ordering::Relaxed);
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
        let out = fs::read_to_string(self.dir.join("extras.json"))
            .is_ok_and(|t| t.contains("\"last_error\":\"login\""));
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
        let text = if self.wait_tip_active {
            lang::t(
                "Click to open the waiting session",
                "Bekleyen oturumu açmak için tıkla",
            )
            .to_string()
        } else {
            let long_name = ["Claude", "Gemini (Antigravity)"];
            let all = [self.sc.q.as_ref(), self.sc.extra.as_ref()];
            let fmt_row = |u: i32, rs: &str| -> String {
                if u < 0 {
                    "—".to_string()
                } else {
                    let mut s = format!("{}{}", lang::pct(100 - u), lang::t(" left", " kaldı"));
                    if !rs.is_empty() {
                        s.push_str(&format!(" ({})", lang::months(rs)));
                    }
                    s
                }
            };
            let mut lines: Vec<String> = Vec::new();
            if self.sc.focus {
                let focus_line = match self.focus_setting {
                    FocusSetting::On => lang::t("Focus mode", "Odak modu"),
                    _ => lang::t("Deep work, keeping quiet", "Derin çalışma, sessizim"),
                };
                lines.push(focus_line.to_string());
            }
            for i in 0..2 {
                let Some(q) = all[i] else {
                    if i == 0 {
                        lines.push(self.stuck_tip().unwrap_or_else(|| {
                            lang::t("Claude: quota could not be read", "Claude: kota okunamadı")
                                .to_string()
                        }));
                    }
                    continue;
                };
                lines.push(format!(
                    "{}  ·  {}{}  ·  {}{}",
                    long_name[i],
                    lang::t("5 hours: ", "5 saat: "),
                    fmt_row(q.su, &q.sr),
                    lang::t("week: ", "hafta: "),
                    fmt_row(q.wu, &q.wr)
                ));
                if i == 0 {
                    if let Some(tip) = self.stuck_tip() {
                        lines.push(format!("    {}", tip));
                    }
                }
                if let Some(ref pool) = q.pool {
                    lines.push(format!(
                        "    {}  ·  {}{}  ·  {}{}",
                        lang::t("Antigravity Claude/GPT pool", "Antigravity Claude/GPT havuzu"),
                        lang::t("5 hours: ", "5 saat: "),
                        fmt_row(pool.su, &pool.sr),
                        lang::t("week: ", "hafta: "),
                        fmt_row(pool.wu, &pool.wr)
                    ));
                }
            }
            lines.push(
                lang::t(
                    "Click Claude: pet it · Hover the quota: see all · Click it: refresh all",
                    "Claude'a tıkla: sev · Kotanın üstüne gel: hepsini gör · Tıkla: hepsini yenile",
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
                IDM_REFRESH => {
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
        if x > WIN_W - self.sc.panel() {
            self.refresh_quota();
            self.refresh_extras();
            self.sc.show_extra(10.0);
        } else if self.sc.mascot_rect().contains(x, y) {
            if self.has_wait_target() {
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
    fn defer_reads_for_fullscreen_or_low_ram() {
        const GB: u64 = 1024 * 1024 * 1024;
        assert!(!defer_reads(false, 8 * GB));
        assert!(defer_reads(true, 8 * GB));
        assert!(!defer_reads(false, GB));
        assert!(defer_reads(false, GB / 2));
        assert!(defer_reads(true, GB));
        // Limit is 700 MB: just below defers, exactly at it reads.
        assert!(defer_reads(false, MIN_FREE_RAM - 1));
        assert!(!defer_reads(false, MIN_FREE_RAM));
        assert_eq!(MIN_FREE_RAM, 700 * 1024 * 1024);
        // Unknown RAM (u64::MAX) never defers by itself.
        assert!(!defer_reads(false, u64::MAX));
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
