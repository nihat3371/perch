use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::lang::MONTHS_EN;
use crate::pty::Pty;
use crate::time_util::{now_unix_f64, now_unix_secs};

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

pub fn has_agy() -> bool {
    agy_path().is_file()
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

/// The last failed screen, for finding out why a read failed. Local file, overwritten every time.
fn claude_debug(step: &str, screen: &str) {
    let _ = fs::write(
        std::env::temp_dir().join("perch-claude-debug.txt"),
        format!("{} {step}\n{screen}", now_unix_secs()),
    );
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
    let mut pty = match Pty::start(&exe.to_string_lossy(), "", cwd.as_deref(), &env, 140, 50, true) {
        Ok(p) => p,
        Err(e) => {
            claude_debug("start failed", &e);
            CLAUDE_STUCK.store(0, Ordering::Relaxed);
            return None;
        }
    };

    // Login, setup and trust screens take Enter (and Esc) as a choice: browser sign-in, a style,
    // trusting the folder. Keys go in only once the prompt is up; on those screens nothing is typed.
    // Generous limits: with little free memory a start that takes 3 s can take over 20.
    let mut ready = false;
    while sw.elapsed().as_secs_f64() < 45.0 {
        thread::sleep(Duration::from_millis(250));
        let j = strip_claude_ansi(&pty.text());
        let stuck = stuck_reason(&j);
        if stuck != 0 {
            claude_debug("start", &j);
            pty.kill();
            CLAUDE_STUCK.store(stuck, Ordering::Relaxed);
            return None;
        }
        let tail: String = {
            let chars: Vec<char> = j.chars().collect();
            if chars.len() > 400 {
                chars[chars.len() - 400..].iter().collect()
            } else {
                j.clone()
            }
        };
        let mut seen = false;
        if tail.contains("Esc to") {
            seen = j.contains("shift+tab");
            pty.write("\x1b");
            pty.clear();
            thread::sleep(Duration::from_millis(1000));
        }
        let after = strip_claude_ansi(&pty.text());
        let stuck = stuck_reason(&after);
        if stuck != 0 {
            pty.kill();
            CLAUDE_STUCK.store(stuck, Ordering::Relaxed);
            return None;
        }
        if seen || after.contains("shift+tab") {
            ready = true;
            break;
        }
    }
    if !ready {
        claude_debug("not ready", &strip_claude_ansi(&pty.text()));
        pty.kill();
        CLAUDE_STUCK.store(0, Ordering::Relaxed);
        return None;
    }
    let mut stuck = 0u8;
    thread::sleep(Duration::from_millis(1000));
    for ch in "/usage".chars() {
        let mut b = [0u8; 4];
        pty.write(ch.encode_utf8(&mut b));
        thread::sleep(Duration::from_millis(50));
    }
    thread::sleep(Duration::from_millis(600));
    pty.write("\r");

    let asked = Instant::now();
    while asked.elapsed().as_secs_f64() < 30.0 {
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
    claude_debug("no usage", &last);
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
    let first = read_agy_once(&exe, timeout_secs, true);
    // Inside a long-running Perch, agy sometimes cannot load user32 on the hidden desktop
    // (root cause unknown). ConPTY shows no window, so the normal desktop is a safe second try.
    if first.get("error").and_then(|e| e.as_str()) == Some("user32") {
        return read_agy_once(&exe, timeout_secs, false);
    }
    first
}

fn read_agy_once(exe: &Path, timeout_secs: f64, hidden: bool) -> Value {
    let cwd = user_profile().to_string_lossy().into_owned();
    let sw = Instant::now();
    let mut pty = match Pty::start(&exe.to_string_lossy(), "", Some(&cwd), &[], 160, 50, hidden) {
        Ok(p) => p,
        Err(e) => return json!({ "ok": false, "groups": [], "error": e }),
    };

    // Keys go in only at the real prompt. On the login menu an Enter picks "Google OAuth"
    // and opens a sign-in page in the user's browser, so a signed-out agy is left alone.
    // agy draws the login menu for a moment at every start, before it loads the saved token,
    // so only a menu still up after 8 s without the prompt means signed out.
    let mut ready = false;
    let mut login_since: Option<Instant> = None;
    while sw.elapsed().as_secs_f64() < 40.0 {
        let joined = strip_agy_ansi(&pty.text());
        if joined.contains("Failed to load user32") {
            pty.kill();
            return json!({ "ok": false, "groups": [], "error": "user32" });
        }
        if joined.contains("for shortcuts") {
            ready = true;
            break;
        }
        if agy_signed_out(&joined) {
            let t = *login_since.get_or_insert_with(Instant::now);
            if t.elapsed().as_secs_f64() > 8.0 {
                pty.kill();
                return json!({ "ok": false, "groups": [], "error": "login" });
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
    if !ready {
        pty.kill();
        return json!({ "ok": false, "groups": [], "error": "timeout" });
    }
    for ch in "/usage".chars() {
        let mut b = [0u8; 4];
        pty.write(ch.encode_utf8(&mut b));
        thread::sleep(Duration::from_millis(50));
    }
    pty.write("\r");

    let mut groups = parse_agy(&strip_agy_ansi(&pty.text()), now_unix_f64());
    let asked = Instant::now();
    while asked.elapsed().as_secs_f64() < timeout_secs {
        let screen = strip_agy_ansi(&pty.text());
        groups = parse_agy(&screen, now_unix_f64());
        // The footer is drawn after every group, so the screen is complete (a full pool shows no "Refreshes in").
        if has_agy_resets(&groups) || (groups.len() >= 2 && screen.contains("Within each group")) {
            break;
        }
        thread::sleep(Duration::from_millis(250));
    }
    let dbg_raw = pty.text();
    pty.kill();

    if groups.is_empty() {
        let _ = fs::write(std::env::temp_dir().join("perch-agy-debug.txt"), format!("{:.1}s
{}", sw.elapsed().as_secs_f64(), dbg_raw));
        json!({ "ok": false, "groups": [], "error": "timeout" })
    } else {
        json!({ "ok": true, "groups": groups, "error": null })
    }
}

fn agy_signed_out(screen: &str) -> bool {
    screen.contains("not signed in") || screen.contains("Select login method")
}

pub fn read_extras_json() -> String {
    let agy = read_agy_block(30.0);
    let obj = json!({ "updated": now_unix_f64(), "agy": agy });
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
        "agy" | "both" => {
            // "both": a Claude read runs alongside in this process, the way Perch starts its reads
            let side = (kind == "both").then(|| {
                let d = exe_dir.to_path_buf();
                thread::spawn(move || read_claude(&d))
            });
            let agy = read_agy_block(30.0);
            if let Some(h) = side {
                let _ = h.join();
            }
            let ok = agy.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
            let obj = json!({ "updated": now_unix_f64(), "agy": agy });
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
