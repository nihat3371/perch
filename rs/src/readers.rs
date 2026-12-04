use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_void, CString};
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

use crate::lang::{to_wide, MONTHS_EN};
use crate::pty::Pty;
use crate::time_util::{local_month_start_unix, now_unix_f64, now_unix_secs, utc_week_bounds};

// ---------------- Paths ----------------

pub fn user_profile() -> PathBuf {
    if let Ok(h) = std::env::var("PERCH_HOME") {
        if !h.is_empty() {
            return PathBuf::from(h);
        }
    }
    if let Ok(h) = std::env::var("USERPROFILE") {
        if !h.is_empty() {
            return PathBuf::from(h);
        }
    }
    PathBuf::from("C:\\")
}

pub fn agy_path() -> PathBuf {
    let local = std::env::var("LOCALAPPDATA")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| user_profile().join("AppData\\Local"));
    local.join("agy\\bin\\agy.exe")
}

pub fn db_paths() -> [PathBuf; 2] {
    let home = user_profile();
    [
        home.join(".opencode-cli\\opencode\\opencode.db"),
        home.join(".local\\share\\opencode\\opencode.db"),
    ]
}

pub fn has_agy() -> bool {
    agy_path().is_file()
}

pub fn has_go() -> bool {
    db_paths().iter().any(|p| p.is_file())
}

pub fn has_extras() -> bool {
    has_agy() || has_go()
}

// ---------------- ANSI Strippers ----------------

fn strip_claude_ansi(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == 0x1b && i + 1 < b.len() {
            match b[i + 1] {
                b'[' => {
                    let mut j = i + 2;
                    while j < b.len()
                        && matches!(b[j], b'0'..=b'9' | b';' | b'?' | b'<' | b'>' | b'=')
                    {
                        j += 1;
                    }
                    if j < b.len() && b[j].is_ascii_alphabetic() {
                        i = j + 1;
                        continue;
                    }
                }
                b']' => {
                    let mut j = i + 2;
                    while j < b.len() && b[j] != 0x07 {
                        j += 1;
                    }
                    if j < b.len() && b[j] == 0x07 {
                        i = j + 1;
                        continue;
                    }
                }
                b'=' | b'>' => {
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn strip_agy_ansi(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == 0x1b && i + 1 < b.len() {
            match b[i + 1] {
                b'[' => {
                    let mut j = i + 2;
                    while j < b.len() && matches!(b[j], b'0'..=b'9' | b';' | b'?') {
                        j += 1;
                    }
                    while j < b.len() && (0x20..=0x2F).contains(&b[j]) {
                        j += 1;
                    }
                    if j < b.len() && (0x40..=0x7E).contains(&b[j]) {
                        i = j + 1;
                        continue;
                    }
                }
                b']' => {
                    let mut j = i + 2;
                    let mut matched = false;
                    while j < b.len() {
                        if b[j] == 0x07 {
                            i = j + 1;
                            matched = true;
                            break;
                        }
                        if b[j] == 0x1b && j + 1 < b.len() && b[j + 1] == b'\\' {
                            i = j + 2;
                            matched = true;
                            break;
                        }
                        j += 1;
                    }
                    if matched {
                        continue;
                    }
                }
                b'(' | b')' => {
                    if i + 2 < b.len() && (b[i + 2].is_ascii_uppercase() || b[i + 2].is_ascii_digit())
                    {
                        i += 3;
                        continue;
                    }
                }
                b'=' | b'>' | b'7' | b'8' => {
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

// ---------------- Claude Reader ----------------

fn clock(t: &str) -> String {
    let s = t.trim();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && i < 2 && b[i].is_ascii_digit() {
        i += 1;
    }
    if i == 0 {
        return s.to_string();
    }
    let Ok(mut h) = s[..i].parse::<u32>() else {
        return s.to_string();
    };
    let mut mi = 0u32;
    if i + 2 < b.len() && b[i] == b':' && b[i + 1].is_ascii_digit() && b[i + 2].is_ascii_digit() {
        if let Ok(m) = s[i + 1..i + 3].parse::<u32>() {
            mi = m;
            i += 3;
        }
    }
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    let rest = &s[i..];
    let is_pm = if rest.starts_with("pm") {
        true
    } else if rest.starts_with("am") {
        false
    } else {
        return s.to_string();
    };
    h %= 12;
    if is_pm {
        h += 12;
    }
    format!("{:02}:{:02}", h, mi)
}

fn nice(reset: &str) -> String {
    let s = reset.trim();
    let b = s.as_bytes();
    if b.len() >= 6
        && b[0].is_ascii_uppercase()
        && b[1].is_ascii_lowercase()
        && b[2].is_ascii_lowercase()
        && b[3] == b' '
    {
        let mon = &s[..3];
        if MONTHS_EN.contains(&mon) {
            let mut j = 4;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j > 4 && s[j..].starts_with(", ") && j + 2 < s.len() {
                let day = &s[4..j];
                let rest = &s[j + 2..];
                return format!("{} {} {}", day, mon, clock(rest));
            }
        }
    }
    clock(s)
}

struct ClaudeBlock {
    used: i32,
    reset: String,
}

fn parse_claude_block(text: &str, title: &str) -> Option<ClaudeBlock> {
    let idx = text.rfind(title)?;
    let part: String = text[idx..].chars().take(400).collect();

    // Find (\d+)% used
    let mut used = None;
    let mut search_from = 0;
    while let Some(pos) = part[search_from..].find("% used") {
        let abs = search_from + pos;
        let bytes = part.as_bytes();
        let mut d_start = abs;
        while d_start > 0 && bytes[d_start - 1].is_ascii_digit() {
            d_start -= 1;
        }
        if d_start < abs {
            if let Ok(n) = part[d_start..abs].parse::<i32>() {
                used = Some(n);
                break;
            }
        }
        search_from = abs + 6;
    }
    let used = used?;

    // Optional Resets ([^(\r\n]+?)\s*\(
    let mut reset = String::new();
    let mut r_from = 0;
    while let Some(pos) = part[r_from..].find("Resets ") {
        let start = r_from + pos + 7;
        let tail = &part[start..];
        let mut end = None;
        for (k, ch) in tail.char_indices() {
            if ch == '(' {
                end = Some(k);
                break;
            }
            if ch == '\r' || ch == '\n' {
                break;
            }
        }
        if let Some(k) = end {
            let captured = tail[..k].trim();
            if !captured.is_empty() {
                reset = nice(captured);
                break;
            }
        }
        r_from = start;
    }

    Some(ClaudeBlock { used, reset })
}

pub static CLAUDE_STUCK: AtomicU8 = AtomicU8::new(0);

pub fn claude_cwd(exe_dir: &Path) -> Option<String> {
    std::env::var("PERCH_CWD")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| exe_dir.parent().map(|p| p.to_string_lossy().into_owned()))
}

fn stuck_reason(screen: &str) -> u8 {
    if screen.contains("Choose the text style") || screen.contains("Let's get started") {
        1
    } else if screen.contains("Quick safety check")
        || screen.contains("isn't trusted")
        || screen.contains("Do you trust the files")
    {
        2
    } else if screen.contains("Select login method")
        || screen.contains("Please run /login")
        || screen.contains("Not logged in")
    {
        3
    } else {
        0
    }
}

pub fn read_claude(exe_dir: &Path) -> Option<String> {
    let exe = user_profile().join(".local\\bin\\claude.exe");
    if !exe.is_file() {
        CLAUDE_STUCK.store(0, Ordering::Relaxed);
        return None;
    }
    let cwd = claude_cwd(exe_dir);

    let env = [
        ("PERCH_PROBE", "1"),
        ("CLAUDE_CODE_CHILD_SESSION", "1"),
    ];
    let sw = Instant::now();
    let Ok(mut pty) = Pty::start(&exe.to_string_lossy(), "", cwd.as_deref(), &env, 140, 50) else {
        CLAUDE_STUCK.store(0, Ordering::Relaxed);
        return None;
    };

    let mut stuck = 0u8;
    while sw.elapsed().as_secs_f64() < 25.0 {
        thread::sleep(Duration::from_millis(250));
        let j = strip_claude_ansi(&pty.text());
        let r = stuck_reason(&j);
        if r != 0 {
            stuck = r;
        }
        let tail: String = {
            let chars: Vec<char> = j.chars().collect();
            if chars.len() > 400 {
                chars[chars.len() - 400..].iter().collect()
            } else {
                j
            }
        };
        if tail.contains("Esc to") {
            pty.write("\x1b");
            pty.clear();
            thread::sleep(Duration::from_millis(1000));
        }
        let after = strip_claude_ansi(&pty.text());
        let r = stuck_reason(&after);
        if r != 0 {
            stuck = r;
        }
        if after.contains("shift+tab") {
            break;
        }
    }
    thread::sleep(Duration::from_millis(1000));
    for ch in "/usage".chars() {
        let mut b = [0u8; 4];
        pty.write(ch.encode_utf8(&mut b));
        thread::sleep(Duration::from_millis(50));
    }
    thread::sleep(Duration::from_millis(600));
    pty.write("\r");

    while sw.elapsed().as_secs_f64() < 40.0 {
        thread::sleep(Duration::from_millis(500));
        let t = strip_claude_ansi(&pty.text());
        let r = stuck_reason(&t);
        if r != 0 {
            stuck = r;
        }
        let s = parse_claude_block(&t, "Current session");
        let w = parse_claude_block(&t, "Current week (all models)");
        if let (Some(sb), Some(wb)) = (s, w) {
            let at = now_unix_secs();
            let sr = serde_json::to_string(&sb.reset).unwrap_or_else(|_| "\"\"".into());
            let wr = serde_json::to_string(&wb.reset).unwrap_or_else(|_| "\"\"".into());
            pty.kill();
            CLAUDE_STUCK.store(0, Ordering::Relaxed);
            return Some(format!(
                "{{\"session\": {{\"used\": {}, \"reset\": {}}}, \"week\": {{\"used\": {}, \"reset\": {}}}, \"at\": {}}}",
                sb.used, sr, wb.used, wr, at
            ));
        }
    }
    let last = strip_claude_ansi(&pty.text());
    let r = stuck_reason(&last);
    if r != 0 {
        stuck = r;
    }
    pty.kill();
    CLAUDE_STUCK.store(stuck, Ordering::Relaxed);
    None
}

// ---------------- Agy Reader ----------------

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn find_unit(text: &str, unit: u8) -> Option<f64> {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            let end_num = i;
            let mut j = i;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < b.len()
                && b[j].to_ascii_lowercase() == unit
                && (j + 1 >= b.len() || !is_word_byte(b[j + 1]))
            {
                if let Ok(v) = text[start..end_num].parse::<f64>() {
                    return Some(v);
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

fn parse_duration(text: &str) -> Option<f64> {
    if text.is_empty() {
        return None;
    }
    let mut total = 0.0;
    let mut found = false;
    for &(u, mult) in &[(b'd', 86_400.0), (b'h', 3_600.0), (b'm', 60.0)] {
        if let Some(v) = find_unit(text, u) {
            total += v * mult;
            found = true;
        }
    }
    if found { Some(total) } else { None }
}

fn find_percent(blk: &str) -> Option<f64> {
    let b = blk.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i < b.len() && b[i] == b'.' && i + 1 < b.len() && b[i + 1].is_ascii_digit() {
                i += 1;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let num_end = i;
            let mut j = i;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < b.len() && b[j] == b'%' {
                if let Ok(v) = blk[start..num_end].parse::<f64>() {
                    return Some(v);
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

fn parse_agy_block(section: &str, label: &str, now: f64) -> Value {
    let blk = if let Some(pos) = section.find(label) {
        let rest = &section[pos + label.len()..];
        let cut1 = rest.find("Weekly Limit Remaining").unwrap_or(rest.len());
        let cut2 = rest.find("Five Hour Limit Remaining").unwrap_or(rest.len());
        &rest[..cut1.min(cut2)]
    } else {
        ""
    };
    let pct = find_percent(blk);
    let secs = blk.find("Refreshes in").and_then(|p| {
        let after = &blk[p + "Refreshes in".len()..];
        let trimmed = after.trim_start_matches(|c: char| c.is_whitespace());
        let line = trimmed.split('\n').next().unwrap_or("");
        parse_duration(line)
    });
    json!({
        "percent": pct,
        "resets_at": secs.map(|s| now + s)
    })
}

fn match_agy_header(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if !trimmed.ends_with("MODELS") {
        return None;
    }
    let prefix = &trimmed[..trimmed.len() - 6];
    let b = prefix.as_bytes();
    let mut start = b.len();
    while start > 0 {
        let c = b[start - 1];
        if c.is_ascii_uppercase()
            || c.is_ascii_digit()
            || matches!(c, b' ' | b'&' | b'/' | b'\'' | b'.' | b'-')
        {
            start -= 1;
        } else {
            break;
        }
    }
    // Find leftmost uppercase letter inside prefix[start..] with at least 2 chars after it before "MODELS"
    let mut pos = start;
    while pos < b.len() {
        if b[pos].is_ascii_uppercase() {
            if b.len() - pos >= 3 {
                return Some(trimmed[pos..].trim().to_string());
            }
            break;
        }
        pos += 1;
    }
    None
}

fn parse_agy(text: &str, now: f64) -> Vec<Value> {
    let norm = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = norm.split('\n').collect();
    let mut headers: Vec<(usize, String)> = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        if let Some(h) = match_agy_header(line) {
            headers.push((idx, h));
        }
    }
    let mut order: Vec<String> = Vec::new();
    let mut found: HashMap<String, Value> = HashMap::new();
    for n in 0..headers.len() {
        let start = headers[n].0 + 1;
        let end = if n + 1 < headers.len() {
            headers[n + 1].0
        } else {
            lines.len()
        };
        let name = headers[n].1.clone();
        let section = if start < end {
            lines[start..end].join("\n")
        } else {
            String::new()
        };
        if !found.contains_key(&name) {
            order.push(name.clone());
        }
        found.insert(
            name.clone(),
            json!({
                "group": name,
                "weekly": parse_agy_block(&section, "Weekly Limit Remaining", now),
                "five_hour": parse_agy_block(&section, "Five Hour Limit Remaining", now)
            }),
        );
    }
    order.into_iter().filter_map(|k| found.remove(&k)).collect()
}

fn has_agy_resets(groups: &[Value]) -> bool {
    if groups.len() < 2 {
        return false;
    }
    for g in &groups[..2] {
        let resets = g
            .get("five_hour")
            .and_then(|fh| fh.get("resets_at"))
            .filter(|v| !v.is_null());
        if resets.is_none() {
            return false;
        }
    }
    true
}

pub fn read_agy_block(timeout_secs: f64) -> Value {
    let exe = agy_path();
    if !exe.is_file() {
        return json!({ "ok": false, "groups": [], "error": "agy_missing" });
    }
    let cwd = user_profile().to_string_lossy().into_owned();
    let sw = Instant::now();
    let mut pty = match Pty::start(&exe.to_string_lossy(), "", Some(&cwd), &[], 160, 50) {
        Ok(p) => p,
        Err(e) => return json!({ "ok": false, "groups": [], "error": e }),
    };

    while sw.elapsed().as_secs_f64() < 12.0 {
        let joined = strip_agy_ansi(&pty.text());
        if joined.contains("shortcuts") || joined.contains('>') {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    for ch in "/usage".chars() {
        let mut b = [0u8; 4];
        pty.write(ch.encode_utf8(&mut b));
        thread::sleep(Duration::from_millis(50));
    }
    pty.write("\r");

    let mut groups = parse_agy(&strip_agy_ansi(&pty.text()), now_unix_f64());
    while sw.elapsed().as_secs_f64() < timeout_secs {
        groups = parse_agy(&strip_agy_ansi(&pty.text()), now_unix_f64());
        if has_agy_resets(&groups) {
            break;
        }
        thread::sleep(Duration::from_millis(250));
    }
    pty.kill();

    if groups.is_empty() {
        json!({ "ok": false, "groups": [], "error": "timeout" })
    } else {
        json!({ "ok": true, "groups": groups, "error": null })
    }
}

// ---------------- OpenCode Go Reader (winsqlite3.dll) ----------------

const SQLITE_OK: c_int = 0;
const SQLITE_BUSY: c_int = 5;
const SQLITE_LOCKED: c_int = 6;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;
const SQLITE_OPEN_READONLY: c_int = 1;
const SQLITE_OPEN_URI: c_int = 0x40;

struct SqliteApi {
    open_v2: unsafe extern "system" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int,
    busy_timeout: unsafe extern "system" fn(*mut c_void, c_int) -> c_int,
    prepare_v2: unsafe extern "system" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int,
    step: unsafe extern "system" fn(*mut c_void) -> c_int,
    column_text: unsafe extern "system" fn(*mut c_void, c_int) -> *const u8,
    column_bytes: unsafe extern "system" fn(*mut c_void, c_int) -> c_int,
    finalize: unsafe extern "system" fn(*mut c_void) -> c_int,
    close: unsafe extern "system" fn(*mut c_void) -> c_int,
    errmsg: unsafe extern "system" fn(*mut c_void) -> *const c_char,
}

unsafe impl Sync for SqliteApi {}
unsafe impl Send for SqliteApi {}

static SQLITE: OnceLock<Option<SqliteApi>> = OnceLock::new();

fn sqlite() -> Option<&'static SqliteApi> {
    SQLITE
        .get_or_init(|| unsafe {
            let name = to_wide("winsqlite3.dll");
            let h = LoadLibraryW(name.as_ptr());
            if h.is_null() {
                return None;
            }
            macro_rules! sym {
                ($s:literal) => {{
                    let p = GetProcAddress(h, concat!($s, "\0").as_ptr());
                    if p.is_none() {
                        return None;
                    }
                    std::mem::transmute(p.unwrap())
                }};
            }
            Some(SqliteApi {
                open_v2: sym!("sqlite3_open_v2"),
                busy_timeout: sym!("sqlite3_busy_timeout"),
                prepare_v2: sym!("sqlite3_prepare_v2"),
                step: sym!("sqlite3_step"),
                column_text: sym!("sqlite3_column_text"),
                column_bytes: sym!("sqlite3_column_bytes"),
                finalize: sym!("sqlite3_finalize"),
                close: sym!("sqlite3_close"),
                errmsg: sym!("sqlite3_errmsg"),
            })
        })
        .as_ref()
}

struct GoRow {
    id: Option<String>,
    model: Option<String>,
    cost: f64,
    time: f64,
}

unsafe fn col_text(api: &SqliteApi, stmt: *mut c_void, col: c_int) -> Option<String> {
    let p = (api.column_text)(stmt, col);
    if p.is_null() {
        return None;
    }
    let len = (api.column_bytes)(stmt, col);
    if len <= 0 {
        return Some(String::new());
    }
    let slice = std::slice::from_raw_parts(p, len as usize);
    Some(String::from_utf8_lossy(slice).into_owned())
}

unsafe fn sqlite_err(api: &SqliteApi, db: *mut c_void, rc: c_int) -> String {
    if !db.is_null() {
        let p = (api.errmsg)(db);
        if !p.is_null() {
            let mut len = 0usize;
            while len < 1024 && *p.add(len) != 0 {
                len += 1;
            }
            if len > 0 {
                let slice = std::slice::from_raw_parts(p as *const u8, len);
                return String::from_utf8_lossy(slice).into_owned();
            }
        }
    }
    format!("sqlite error {}", rc)
}

fn is_locked(rc: c_int, msg: &str) -> bool {
    rc == SQLITE_BUSY || rc == SQLITE_LOCKED || msg.to_ascii_lowercase().contains("locked")
}

fn read_go_db(path: &Path) -> Result<Vec<GoRow>, String> {
    let api = sqlite().ok_or_else(|| "winsqlite3.dll unavailable".to_string())?;
    let p_str = path.to_string_lossy();
    let uri = format!(
        "file:{}?mode=ro",
        p_str
            .replace('\\', "/")
            .replace('%', "%25")
            .replace('?', "%3F")
            .replace('#', "%23")
    );
    let uri_c = CString::new(uri).map_err(|_| "invalid path".to_string())?;
    let sql_check = CString::new("select 1 from sqlite_master where type='table' and name='message'").unwrap();
    let sql_fast = CString::new(
        "select id, json_extract(data,'$.cost'), json_extract(data,'$.time.created'), json_extract(data,'$.modelID') from message \
         where json_extract(data,'$.providerID')='opencode-go' and json_extract(data,'$.cost') is not null and json_extract(data,'$.time.created') is not null",
    )
    .unwrap();
    let sql_fallback = CString::new("select id, data from message").unwrap();

    for attempt in 0..3 {
        unsafe {
            let mut db: *mut c_void = null_mut();
            let mut stmt: *mut c_void = null_mut();

            let cleanup = |stmt: *mut c_void, db: *mut c_void| {
                if !stmt.is_null() {
                    (api.finalize)(stmt);
                }
                if !db.is_null() {
                    (api.close)(db);
                }
            };

            let mut rc = (api.open_v2)(
                uri_c.as_ptr(),
                &mut db,
                SQLITE_OPEN_READONLY | SQLITE_OPEN_URI,
                null(),
            );
            if rc != SQLITE_OK {
                let err = sqlite_err(api, db, rc);
                cleanup(stmt, db);
                if is_locked(rc, &err) && attempt < 2 {
                    thread::sleep(Duration::from_millis(500));
                    continue;
                }
                return Err(err);
            }
            (api.busy_timeout)(db, 2000);

            rc = (api.prepare_v2)(db, sql_check.as_ptr(), -1, &mut stmt, null_mut());
            if rc != SQLITE_OK {
                let err = sqlite_err(api, db, rc);
                cleanup(stmt, db);
                if is_locked(rc, &err) && attempt < 2 {
                    thread::sleep(Duration::from_millis(500));
                    continue;
                }
                return Err(err);
            }
            rc = (api.step)(stmt);
            (api.finalize)(stmt);
            stmt = null_mut();
            if rc == SQLITE_DONE {
                cleanup(stmt, db);
                return Ok(Vec::new());
            }
            if rc != SQLITE_ROW {
                let err = sqlite_err(api, db, rc);
                cleanup(stmt, db);
                if is_locked(rc, &err) && attempt < 2 {
                    thread::sleep(Duration::from_millis(500));
                    continue;
                }
                return Err(err);
            }

            // Fast path with JSON1
            rc = (api.prepare_v2)(db, sql_fast.as_ptr(), -1, &mut stmt, null_mut());
            if rc == SQLITE_OK {
                let mut fast = Vec::new();
                loop {
                    rc = (api.step)(stmt);
                    if rc != SQLITE_ROW {
                        break;
                    }
                    let Some(cost_s) = col_text(api, stmt, 1) else { continue };
                    let Some(created_s) = col_text(api, stmt, 2) else { continue };
                    let Ok(cost) = cost_s.trim().parse::<f64>() else { continue };
                    let Ok(mut created) = created_s.trim().parse::<f64>() else { continue };
                    if created > 1e11 {
                        created /= 1000.0;
                    }
                    fast.push(GoRow {
                        id: col_text(api, stmt, 0),
                        cost,
                        time: created,
                        model: col_text(api, stmt, 3),
                    });
                }
                if rc == SQLITE_DONE {
                    cleanup(stmt, db);
                    return Ok(fast);
                }
                let ferr = sqlite_err(api, db, rc);
                cleanup(stmt, db);
                if is_locked(rc, &ferr) && attempt < 2 {
                    thread::sleep(Duration::from_millis(500));
                    continue;
                }
                return Err(ferr);
            }
            if !stmt.is_null() {
                (api.finalize)(stmt);
                stmt = null_mut();
            }

            // Fallback without JSON1
            rc = (api.prepare_v2)(db, sql_fallback.as_ptr(), -1, &mut stmt, null_mut());
            if rc != SQLITE_OK {
                let err = sqlite_err(api, db, rc);
                cleanup(stmt, db);
                if is_locked(rc, &err) && attempt < 2 {
                    thread::sleep(Duration::from_millis(500));
                    continue;
                }
                return Err(err);
            }
            let mut rows = Vec::new();
            loop {
                rc = (api.step)(stmt);
                if rc != SQLITE_ROW {
                    break;
                }
                let rid = col_text(api, stmt, 0);
                let Some(data) = col_text(api, stmt, 1) else { continue };
                if !data.contains("opencode-go") {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<Value>(&data) else { continue };
                let Some(obj) = v.as_object() else { continue };
                if obj.get("providerID").and_then(|x| x.as_str()) != Some("opencode-go") {
                    continue;
                }
                let Some(cost) = obj.get("cost").and_then(|x| x.as_f64()) else { continue };
                let Some(mut created) = obj
                    .get("time")
                    .and_then(|t| t.get("created"))
                    .and_then(|x| x.as_f64())
                else {
                    continue;
                };
                if created > 1e11 {
                    created /= 1000.0;
                }
                let model = obj.get("modelID").and_then(|x| x.as_str()).map(String::from);
                rows.push(GoRow {
                    id: rid,
                    cost,
                    time: created,
                    model,
                });
            }
            if rc != SQLITE_DONE {
                let err = sqlite_err(api, db, rc);
                cleanup(stmt, db);
                if is_locked(rc, &err) && attempt < 2 {
                    thread::sleep(Duration::from_millis(500));
                    continue;
                }
                return Err(err);
            }
            cleanup(stmt, db);
            return Ok(rows);
        }
    }
    Ok(Vec::new())
}

fn percent(spend: f64, limit: f64) -> f64 {
    if limit > 0.0 {
        (1.0 - spend / limit).max(0.0) * 100.0
    } else {
        0.0
    }
}

pub fn read_go_block() -> Value {
    let mut rows: Vec<GoRow> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut opened = 0usize;
    let mut last_error: Option<String> = None;

    for path in db_paths() {
        match read_go_db(&path) {
            Ok(got) => {
                opened += 1;
                for r in got {
                    if let Some(ref id) = r.id {
                        if !seen.insert(id.clone()) {
                            continue;
                        }
                    }
                    rows.push(r);
                }
            }
            Err(e) => {
                last_error = Some(e);
            }
        }
    }

    if opened == 0 {
        return json!({
            "ok": false,
            "data": null,
            "error": last_error.unwrap_or_else(|| "db_missing".to_string())
        });
    }

    let now_epoch = now_unix_f64();
    let mut items: Vec<GoRow> = rows.into_iter().filter(|r| r.time <= now_epoch).collect();
    items.sort_by(|a, b| a.time.total_cmp(&b.time));

    let limit5 = 12.0;
    let limit_w = 30.0;

    let five = if items.is_empty() {
        json!({ "percent": 100.0, "spend": 0.0, "limit": limit5, "resets_at": null, "active": false })
    } else {
        let mut start = items[0].time;
        for it in &items {
            if it.time >= start + 18_000.0 {
                start = it.time;
            }
        }
        if now_epoch >= start + 18_000.0 {
            json!({ "percent": 100.0, "spend": 0.0, "limit": limit5, "resets_at": null, "active": false })
        } else {
            let spend: f64 = items
                .iter()
                .filter(|it| it.time >= start && it.time < start + 18_000.0)
                .map(|it| it.cost)
                .sum();
            json!({
                "percent": percent(spend, limit5),
                "spend": spend,
                "limit": limit5,
                "resets_at": start + 18_000.0,
                "active": true
            })
        }
    };

    let (ws, we) = utc_week_bounds();
    let week_spend: f64 = items
        .iter()
        .filter(|it| it.time >= ws && it.time < we)
        .map(|it| it.cost)
        .sum();
    let week = json!({
        "percent": percent(week_spend, limit_w),
        "spend": week_spend,
        "limit": limit_w,
        "resets_at": we
    });

    let ms = local_month_start_unix();
    let mut month_spend = 0.0;
    let mut per: HashMap<String, f64> = HashMap::new();
    for it in &items {
        if it.time >= ms {
            month_spend += it.cost;
        }
        if it.time >= ws && it.time < we {
            let m = it.model.clone().unwrap_or_else(|| "?".to_string());
            *per.entry(m).or_insert(0.0) += it.cost;
        }
    }
    let mut top: Vec<(String, f64)> = per.into_iter().collect();
    top.sort_by(|a, b| b.1.total_cmp(&a.1));
    let models: Vec<Value> = top
        .into_iter()
        .take(3)
        .map(|(m, c)| json!({ "model": m, "cost": c }))
        .collect();

    let month = json!({ "spend": month_spend, "limit": 60.0 });
    let data = json!({
        "five_hour": five,
        "week": week,
        "month": month,
        "models": models
    });
    json!({ "ok": true, "data": data, "error": null })
}

pub fn read_go_json() -> String {
    let obj = json!({ "updated": now_unix_f64(), "go": read_go_block() });
    obj.to_string()
}

pub fn read_extras_json() -> String {
    let go = read_go_block();
    let agy = read_agy_block(25.0);
    let obj = json!({ "updated": now_unix_f64(), "agy": agy, "go": go });
    obj.to_string()
}

pub fn probe(exe_dir: &Path, kind: &str, out_path: &str) -> i32 {
    let kind = kind.trim().to_ascii_lowercase();
    let out_path = out_path.trim();
    if out_path.is_empty() {
        return 1;
    }
    match kind.as_str() {
        "claude" => match read_claude(exe_dir) {
            Some(json_str) => {
                if fs::write(out_path, json_str.as_bytes()).is_ok() { 0 } else { 1 }
            }
            None => {
                let _ = fs::write(out_path, b"{}");
                1
            }
        },
        "agy" => {
            let agy = read_agy_block(25.0);
            let ok = agy.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
            let obj = json!({ "updated": now_unix_f64(), "agy": agy });
            let _ = fs::write(out_path, obj.to_string().as_bytes());
            if ok { 0 } else { 1 }
        }
        "go" => {
            let go = read_go_block();
            let ok = go.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
            let obj = json!({ "updated": now_unix_f64(), "go": go });
            let _ = fs::write(out_path, obj.to_string().as_bytes());
            if ok { 0 } else { 1 }
        }
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stuck_reason_setup() {
        assert_eq!(
            stuck_reason("Welcome to Claude Code!\r\nLet's get started.\r\nChoose the text style that looks best"),
            1
        );
        assert_eq!(stuck_reason("\u{feff}  Choose the text style  "), 1);
        assert_eq!(stuck_reason("Let's get started\r\n"), 1);
    }

    #[test]
    fn stuck_reason_trust() {
        assert_eq!(
            stuck_reason("Quick safety check: Is this a project you created or one you trust?\r\nC:\\Users\\şğü\\proje"),
            2
        );
        assert_eq!(
            stuck_reason("Do you trust the files in this folder?\r\n1. Yes, proceed\r\nEsc to cancel"),
            2
        );
        assert_eq!(
            stuck_reason("Claude Code didn't start because this folder isn't trusted.\r\n"),
            2
        );
    }

    #[test]
    fn stuck_reason_login() {
        assert_eq!(stuck_reason("Select login method:\r\n1. Claude account"), 3);
        assert_eq!(stuck_reason("Invalid API key · Please run /login\r\n"), 3);
        assert_eq!(stuck_reason("  Not logged in  "), 3);
    }

    #[test]
    fn stuck_reason_normal_usage_is_zero() {
        let screen = "\x1b[1mCurrent session\x1b[0m\r\n  18% used\r\n  Resets 3pm (Europe/Istanbul)\r\n\
                      Current week (all models)\r\n  7% used\r\n  Resets Dec 8, 1am (Europe/Istanbul)\r\n";
        assert_eq!(stuck_reason(&strip_claude_ansi(screen)), 0);
        assert_eq!(stuck_reason(""), 0);
    }
}
