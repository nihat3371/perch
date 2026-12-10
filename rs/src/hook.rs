use std::fs;
use std::mem::size_of;
use std::path::Path;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM};
use windows_sys::Win32::Storage::FileSystem::ReadFile;
use windows_sys::Win32::System::Console::{
    AttachConsole, FreeConsole, GetConsoleWindow, GetStdHandle, ATTACH_PARENT_PROCESS, STD_INPUT_HANDLE,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindow, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
    GW_OWNER,
};

use crate::time_util::now_unix_secs;

struct FindAncestorCtx<'a> {
    chain: &'a [u32],
    best_idx: usize,
    best_hwnd: usize,
}

unsafe extern "system" fn enum_ancestor_wnd(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    if !GetWindow(hwnd, GW_OWNER).is_null() {
        return 1;
    }
    if GetWindowTextLengthW(hwnd) <= 0 {
        return 1;
    }
    let mut wpid: u32 = 0;
    GetWindowThreadProcessId(hwnd, &mut wpid);
    if wpid == 0 {
        return 1;
    }
    let ctx = &mut *(lparam as *mut FindAncestorCtx);
    if let Some(idx) = ctx.chain.iter().position(|&p| p == wpid) {
        if idx < ctx.best_idx {
            ctx.best_idx = idx;
            ctx.best_hwnd = hwnd as usize;
            if idx == 0 {
                return 0;
            }
        }
    }
    1
}

/// A classic console window belongs to conhost (a child, not an ancestor), and Windows Terminal's
/// console window is a hidden stand-in owned by the terminal window. Ask the console itself first.
fn console_hwnd() -> usize {
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return 0;
        }
        let mut h = GetConsoleWindow();
        if !h.is_null() && IsWindowVisible(h) == 0 {
            h = GetWindow(h, GW_OWNER);
        }
        let r = if !h.is_null() && IsWindowVisible(h) != 0 { h as usize } else { 0 };
        FreeConsole();
        r
    }
}

/// Walk the parent process chain from Perch's parent upward (max 12 steps) and
/// return the first ancestor owning a visible, unowned top-level window with a title.
fn find_session_hwnd() -> usize {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == INVALID_HANDLE_VALUE {
            return 0;
        }
        // (pid, parent pid, is explorer.exe)
        let mut procs: Vec<(u32, u32, bool)> = Vec::with_capacity(256);
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                let n = pe.szExeFile.iter().position(|&c| c == 0).unwrap_or(pe.szExeFile.len());
                let name = String::from_utf16_lossy(&pe.szExeFile[..n]);
                procs.push((pe.th32ProcessID, pe.th32ParentProcessID, name.eq_ignore_ascii_case("explorer.exe")));
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);

        let parent_of = |pid: u32| -> u32 {
            procs
                .iter()
                .find(|&&(p, _, _)| p == pid)
                .map_or(0, |&(_, pp, _)| pp)
        };
        // The shell (explorer) owns the desktop and unrelated folder windows: never a session window.
        let is_explorer = |pid: u32| procs.iter().any(|&(p, _, e)| p == pid && e);

        let my_pid = GetCurrentProcessId();
        let mut chain: Vec<u32> = Vec::with_capacity(12);
        let mut cur = parent_of(my_pid);
        for _ in 0..12 {
            if cur == 0 || chain.contains(&cur) || is_explorer(cur) {
                break;
            }
            chain.push(cur);
            cur = parent_of(cur);
        }
        if chain.is_empty() {
            return 0;
        }

        let mut ctx = FindAncestorCtx {
            chain: &chain,
            best_idx: usize::MAX,
            best_hwnd: 0,
        };
        EnumWindows(
            Some(enum_ancestor_wnd),
            (&mut ctx as *mut FindAncestorCtx) as LPARAM,
        );
        ctx.best_hwnd
    }
}

pub fn read_stdin_bytes() -> Vec<u8> {
    let mut out = Vec::new();
    unsafe {
        let h: HANDLE = GetStdHandle(STD_INPUT_HANDLE);
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut buf = [0u8; 4096];
        loop {
            let mut n: u32 = 0;
            let ok = ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut());
            if ok == 0 || n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
    }
    out
}

pub fn strip_bom_utf8(bytes: &[u8]) -> String {
    let slice = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8_lossy(slice)
        .trim_start_matches('\u{FEFF}')
        .to_string()
}

pub fn run(dir: &Path) -> i32 {
    if std::env::var("PERCH_PROBE").as_deref() == Ok("1") {
        return 0;
    }
    let raw = read_stdin_bytes();
    if raw.is_empty() {
        return 0;
    }
    let text = strip_bom_utf8(&raw);
    let Ok(val) = serde_json::from_str::<serde_json::Value>(text.trim()) else {
        return 0;
    };
    let Some(obj) = val.as_object() else {
        return 0;
    };
    let ev = obj
        .get("hook_event_name")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let raw_sid = obj
        .get("session_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let sid: String = raw_sid
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if sid.is_empty() {
        return 0;
    }

    let state_dir = dir.join("state");
    let file_path = state_dir.join(format!("{}.txt", sid));

    let (st, det): (Option<&str>, &str) = match ev {
        "UserPromptSubmit" | "PostToolUse" => (Some("think"), ""),
        "PreToolUse" => {
            let tool = obj
                .get("tool_name")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            (Some("tool"), tool)
        }
        "PermissionRequest" => (Some("wait"), ""),
        "Notification" => {
            let msg = obj
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if msg.to_ascii_lowercase().contains("permission") {
                (Some("wait"), "")
            } else {
                (None, "")
            }
        }
        "Stop" => (Some("done"), ""),
        "SessionEnd" => {
            let _ = fs::remove_file(&file_path);
            return 0;
        }
        _ => (None, ""),
    };

    if let Some(state_name) = st {
        if fs::create_dir_all(&state_dir).is_ok() {
            let hwnd = match console_hwnd() { 0 => find_session_hwnd(), h => h };
            let content = format!("{}|{}|{}|{}", state_name, det, now_unix_secs(), hwnd);
            crate::status::atomic_write(&file_path, content.as_bytes());
        }
    }
    0
}
