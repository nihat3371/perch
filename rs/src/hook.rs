use std::fs;
use std::path::Path;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::ReadFile;
use windows_sys::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE};

use crate::time_util::now_unix_secs;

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
            let content = format!("{}|{}|{}", state_name, det, now_unix_secs());
            let _ = fs::write(&file_path, content.as_bytes());
        }
    }
    0
}
