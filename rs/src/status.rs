use std::fs;
use std::path::Path;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    MoveFileExW, WriteFile, MOVEFILE_REPLACE_EXISTING,
};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_OUTPUT_HANDLE};

use crate::hook::{read_stdin_bytes, strip_bom_utf8};
use crate::lang::{self, to_wide};
use crate::time_util::{format_local_reset, now_unix_secs, round_half_away_from_zero};

pub fn write_stdout_bytes(data: &[u8]) {
    unsafe {
        let h: HANDLE = GetStdHandle(STD_OUTPUT_HANDLE);
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            return;
        }
        let mut off = 0usize;
        while off < data.len() {
            let mut written: u32 = 0;
            let ok = WriteFile(
                h,
                data[off..].as_ptr(),
                (data.len() - off) as u32,
                &mut written,
                null_mut(),
            );
            if ok == 0 || written == 0 {
                break;
            }
            off += written as usize;
        }
    }
}

pub fn atomic_write(path: &Path, content: &[u8]) -> bool {
    let tmp_name = format!(
        "{}.{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
        std::process::id()
    );
    let tmp = path.with_file_name(tmp_name);
    if fs::write(&tmp, content).is_err() {
        return false;
    }
    let tmp_w = to_wide(&tmp.to_string_lossy());
    let dst_w = to_wide(&path.to_string_lossy());
    unsafe {
        if MoveFileExW(tmp_w.as_ptr(), dst_w.as_ptr(), MOVEFILE_REPLACE_EXISTING) != 0 {
            return true;
        }
    }
    let _ = fs::remove_file(&tmp);
    false
}

fn parse_used(obj: &serde_json::Map<String, serde_json::Value>) -> Option<i32> {
    let v = obj.get("used_percentage")?.as_f64()?;
    Some(round_half_away_from_zero(v))
}

fn parse_reset(obj: &serde_json::Map<String, serde_json::Value>, include_day: bool) -> String {
    let Some(val) = obj.get("resets_at") else {
        return String::new();
    };
    if val.is_null() {
        return String::new();
    }
    let Some(mut v) = val.as_f64() else {
        return String::new();
    };
    if v > 1e11 {
        v /= 1000.0;
    }
    // A reset already past (stale input) would read as tomorrow once stamped with now
    if v as i64 <= crate::time_util::now_unix_secs() {
        return String::new();
    }
    format_local_reset(v as i64, include_day)
}

// Both CLI and GUI processes use the same short OS file lock. Never hold it while probing.
pub fn publish(dir:&Path,bytes:&[u8],expected:Option<&Option<Vec<u8>>>)->bool{
    use std::os::windows::fs::OpenOptionsExt;
    let usage=dir.join("usage.json");
    for _ in 0..20{
        if let Ok(_lock)=fs::OpenOptions::new().create(true).truncate(false).write(true).share_mode(0).open(dir.join("usage.lock")){
            if expected.is_some_and(|old| *old!=fs::read(&usage).ok()){return false}
            return atomic_write(&usage,bytes)
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    false
}

pub fn run(dir: &Path) -> i32 {
    let raw = read_stdin_bytes();
    if raw.is_empty() {
        return 0;
    }
    let text = strip_bom_utf8(&raw);
    let Ok(val) = serde_json::from_str::<serde_json::Value>(text.trim()) else {
        return 0;
    };
    let Some(rl) = val.get("rate_limits").and_then(|v| v.as_object()) else {
        return 0;
    };
    let Some(fh) = rl.get("five_hour").and_then(|v| v.as_object()) else {
        return 0;
    };
    let Some(sd) = rl.get("seven_day").and_then(|v| v.as_object()) else {
        return 0;
    };
    let (Some(su), Some(wu)) = (parse_used(fh), parse_used(sd)) else {
        return 0;
    };
    let sr = parse_reset(fh, false);
    let wr = parse_reset(sd, true);
    let sr_json = serde_json::to_string(&sr).unwrap_or_else(|_| "\"\"".to_string());
    let wr_json = serde_json::to_string(&wr).unwrap_or_else(|_| "\"\"".to_string());
    let now = now_unix_secs();

    let json = format!(
        "{{\"session\": {{\"used\": {}, \"reset\": {}}}, \"week\": {{\"used\": {}, \"reset\": {}}}, \"at\": {}, \"src\": \"statusline\"}}",
        su, sr_json, wu, wr_json, now
    );
    if !publish(dir, json.as_bytes(),None) {
        return 0;
    }

    lang::load();
    let line = format!(
        "✻ {}{}  ·  {}{}{}",
        lang::t("5h ", "5s "),
        lang::pct(if wu>=100 {0} else {100 - su}),
        lang::t("wk ", "hf "),
        lang::pct(100 - wu),
        lang::t(" left", " kaldı")
    );
    write_stdout_bytes(line.as_bytes());
    0
}
