use std::fs;
use std::path::Path;

use serde_json::Value;
use windows_sys::Win32::Foundation::SYSTEMTIME;

use crate::hook::strip_bom_utf8;
use crate::lang::{self, MONTHS_EN};
use crate::status::atomic_write;
use crate::time_util::{
    add_local_day, format_local_reset, local_st_to_unix, now_unix_f64, now_unix_secs,
    round_half_to_even, unix_to_local_st,
};

pub const MAX_HISTORY: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuotaSample {
    pub at: i64,
    pub used: i32,
    pub reset: String,
}

/// Returns the trailing slice of `history` belonging to the latest 5h window
/// (dropping entries before any reset change, usage drop, or backward timestamp).
fn current_window(history: &[QuotaSample]) -> &[QuotaSample] {
    if history.is_empty() {
        return history;
    }
    let mut start = history.len() - 1;
    while start > 0 {
        let prev = &history[start - 1];
        let cur = &history[start];
        if cur.reset != prev.reset || cur.used < prev.used || cur.at < prev.at {
            break;
        }
        start -= 1;
    }
    &history[start..]
}

/// Append a new Claude 5h reading, dropping entries from an earlier 5h window
/// and keeping at most 64 entries. Returns true if history changed.
pub fn push_history(history: &mut Vec<QuotaSample>, at: i64, used: i32, reset: &str) -> bool {
    if used < 0 {
        return false;
    }
    let reset_trimmed = reset.trim();
    if let Some(last) = history.last() {
        if last.at == at && last.used == used && last.reset == reset_trimmed {
            return false;
        }
        if last.reset != reset_trimmed || used < last.used || at < last.at {
            history.clear();
        }
    }
    history.push(QuotaSample {
        at,
        used,
        reset: reset_trimmed.to_string(),
    });
    if history.len() > MAX_HISTORY {
        let excess = history.len() - MAX_HISTORY;
        history.drain(0..excess);
    }
    true
}

pub fn load_history(dir: &Path) -> Vec<QuotaSample> {
    let Ok(bytes) = fs::read(dir.join("history.json")) else {
        return Vec::new();
    };
    let text = strip_bom_utf8(&bytes);
    let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(text.trim()) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len().min(MAX_HISTORY));
    for item in arr {
        let Some(obj) = item.as_object() else { continue };
        let Some(at) = obj.get("at").and_then(|v| v.as_i64()) else { continue };
        let Some(used) = obj.get("used").and_then(|v| v.as_i64()).map(|u| u as i32) else {
            continue;
        };
        let reset = obj
            .get("reset")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        push_history(&mut out, at, used, reset);
    }
    out
}

pub fn save_history(dir: &Path, history: &[QuotaSample]) {
    let mut buf = String::from("[");
    for (i, s) in history.iter().enumerate() {
        if i > 0 {
            buf.push(',');
        }
        let r_json = serde_json::to_string(&s.reset).unwrap_or_else(|_| "\"\"".to_string());
        buf.push_str(&format!(
            "{{\"at\":{},\"used\":{},\"reset\":{}}}",
            s.at, s.used, r_json
        ));
    }
    buf.push(']');
    atomic_write(&dir.join("history.json"), buf.as_bytes());
}

/// Forecast unix timestamp when Claude 5h quota hits 100%, if before the window's reset.
/// Requires inside the current window: >= 2 readings spanning >= 15 min, and used rose
/// by >= 3 points over the last <= 60 min.
pub fn forecast(history: &[QuotaSample], now: i64) -> Option<i64> {
    let win = current_window(history);
    if win.len() < 2 {
        return None;
    }
    let last = win.last()?;
    if last.used < 0 || last.used >= 100 {
        return None;
    }
    let reset_unix = reset_at(&last.reset, last.at)?;
    if now >= reset_unix {
        return None;
    }
    let cutoff = now - 3600;
    let first = win
        .iter()
        .find(|e| e.at >= cutoff && last.at - e.at <= 3600)?;
    let dt = last.at - first.at;
    if dt < 900 {
        return None;
    }
    let du = last.used - first.used;
    if du < 3 {
        return None;
    }
    let rate = (du as f64) / (dt as f64);
    let run_out = last.at + (((100 - last.used) as f64) / rate).round() as i64;
    if run_out <= now || run_out >= reset_unix {
        return None;
    }
    Some(run_out)
}

#[derive(Clone, Debug)]
pub struct Quota {
    pub su: i32,
    pub wu: i32,
    pub sr: String,
    pub wr: String,
    pub at: i64,
    pub pool: Option<Box<Quota>>,
    pub note: String,
}

impl Quota {
    pub fn age(&self) -> f64 {
        (now_unix_secs() - self.at) as f64
    }

    pub fn load(dir: &Path) -> Option<Self> {
        let bytes = fs::read(dir.join("usage.json")).ok()?;
        let text = strip_bom_utf8(&bytes);
        let v: Value = serde_json::from_str(text.trim()).ok()?;
        let s = v.get("session")?.as_object()?;
        let w = v.get("week")?.as_object()?;
        let su = s.get("used")?.as_i64()? as i32;
        let sr = s.get("reset")?.as_str()?.to_string();
        let wu = w.get("used")?.as_i64()? as i32;
        let wr = w.get("reset")?.as_str()?.to_string();
        let at = v.get("at")?.as_i64()?;
        Some(Quota {
            su,
            wu,
            sr,
            wr,
            at,
            pool: None,
            note: String::new(),
        })
    }

    pub fn load_extras(dir: &Path) -> [Option<Quota>; 2] {
        let mut r: [Option<Quota>; 2] = [None, None];
        let Ok(bytes) = fs::read(dir.join("extras.json")) else {
            return r;
        };
        let text = strip_bom_utf8(&bytes);
        let Ok(v) = serde_json::from_str::<Value>(text.trim()) else {
            return r;
        };
        let Some(at) = v.get("updated").and_then(|x| x.as_f64()).map(|f| f as i64) else {
            return r;
        };

        let mut claude_pool: Option<Quota> = None;
        if let Some(groups) = v
            .get("agy")
            .and_then(|a| a.get("groups"))
            .and_then(|g| g.as_array())
        {
            for grp in groups {
                let Some(name) = grp.get("group").and_then(|x| x.as_str()) else {
                    continue;
                };
                if name == "GEMINI MODELS" {
                    r[0] = Some(from_gauge(grp.get("five_hour"), grp.get("weekly"), at));
                } else if name.starts_with("CLAUDE") {
                    claude_pool = Some(from_gauge(grp.get("five_hour"), grp.get("weekly"), at));
                }
            }
        }
        if let (Some(ref mut gem), Some(pool)) = (&mut r[0], claude_pool) {
            gem.pool = Some(Box::new(pool));
        }

        if let Some(gd) = v.get("go").and_then(|g| g.get("data")) {
            if gd.is_object() {
                let mut q = from_gauge(gd.get("five_hour"), gd.get("week"), at);
                if let Some(spend) = gd
                    .get("month")
                    .and_then(|m| m.get("spend"))
                    .and_then(|x| x.as_f64())
                {
                    q.note = format!("{}{:.2} / $60", lang::t("month: $", "ay: $"), spend);
                }
                if let Some(models) = gd.get("models").and_then(|m| m.as_array()) {
                    for m in models {
                        if let (Some(name), Some(cost)) = (
                            m.get("model").and_then(|x| x.as_str()),
                            m.get("cost").and_then(|x| x.as_f64()),
                        ) {
                            q.note.push_str(&format!("  ·  {} ${:.2}", name, cost));
                        }
                    }
                }
                r[1] = Some(q);
            }
        }
        r
    }

    pub fn reset_since(&self) -> bool {
        let now = now_unix_secs();
        for r in [&self.sr, &self.wr] {
            if let Some(t) = reset_at(r, self.at) {
                if t <= now {
                    return true;
                }
            }
        }
        false
    }
}

fn from_gauge(short_m: Option<&Value>, long_m: Option<&Value>, at: i64) -> Quota {
    let get_f64 = |m: Option<&Value>, k: &str| m.and_then(|v| v.get(k)).and_then(|v| v.as_f64());
    let su = get_f64(short_m, "percent").map_or(-1, |p| 100 - round_half_to_even(p));
    let wu = get_f64(long_m, "percent").map_or(-1, |p| 100 - round_half_to_even(p));
    let sr = get_f64(short_m, "resets_at")
        .map(|ts| format_local_reset(ts as i64, false))
        .unwrap_or_default();
    let wr = get_f64(long_m, "resets_at")
        .map(|ts| format_local_reset(ts as i64, true))
        .unwrap_or_default();
    Quota {
        su,
        wu,
        sr,
        wr,
        at,
        pool: None,
        note: String::new(),
    }
}

fn parse_hm(s: &str) -> Option<(u16, u16)> {
    let (h_str, m_str) = s.split_once(':')?;
    if h_str.is_empty() || h_str.len() > 2 || m_str.len() != 2 {
        return None;
    }
    let h: u16 = h_str.parse().ok()?;
    let m: u16 = m_str.parse().ok()?;
    if h <= 23 && m <= 59 {
        Some((h, m))
    } else {
        None
    }
}

fn parse_d_mmm_hm(s: &str) -> Option<(u16, u16, u16, u16)> {
    let mut parts = s.split(' ');
    let d_str = parts.next()?;
    let mon_str = parts.next()?;
    let hm_str = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if d_str.is_empty() || d_str.len() > 2 {
        return None;
    }
    let d: u16 = d_str.parse().ok()?;
    if !(1..=31).contains(&d) {
        return None;
    }
    let mon_idx = MONTHS_EN.iter().position(|&m| m == mon_str)?;
    let (h, mi) = parse_hm(hm_str)?;
    Some((d, (mon_idx + 1) as u16, h, mi))
}

/// First local moment matching "23:10" or "8 Dec 01:00" that is not before `from_unix`.
pub fn reset_at(reset: &str, from_unix: i64) -> Option<i64> {
    let s = reset.trim();
    if s.is_empty() {
        return None;
    }
    let from_st = unix_to_local_st(from_unix)?;
    if let Some((h, mi)) = parse_hm(s) {
        let mut st = SYSTEMTIME {
            wYear: from_st.wYear,
            wMonth: from_st.wMonth,
            wDay: from_st.wDay,
            wHour: h,
            wMinute: mi,
            wSecond: 0,
            wMilliseconds: 0,
            wDayOfWeek: 0,
        };
        let mut t = local_st_to_unix(&st)?;
        if t < from_unix {
            st = add_local_day(&st)?;
            t = local_st_to_unix(&st)?;
        }
        return Some(t);
    }
    if let Some((d, mon, h, mi)) = parse_d_mmm_hm(s) {
        let mut st = SYSTEMTIME {
            wYear: from_st.wYear,
            wMonth: mon,
            wDay: d,
            wHour: h,
            wMinute: mi,
            wSecond: 0,
            wMilliseconds: 0,
            wDayOfWeek: 0,
        };
        let mut t = local_st_to_unix(&st)?;
        if t < from_unix - 86_400 {
            st.wYear += 1;
            t = local_st_to_unix(&st)?;
        }
        return Some(t);
    }
    None
}

pub fn left_text(reset: &str) -> String {
    let now_f = now_unix_f64();
    let Some(rt) = reset_at(reset, now_f.ceil() as i64) else {
        return String::new();
    };
    let diff = rt as f64 - now_f;
    if diff < 60.0 {
        return lang::t("now", "şimdi").to_string();
    }
    let d_lbl = lang::t("d", "g");
    let h_lbl = lang::t("h", "s");
    let m_lbl = lang::t("m", "d");
    let secs = diff as i64;
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    if days >= 1 {
        if hours > 0 {
            format!("{}{} {}{}", days, d_lbl, hours, h_lbl)
        } else {
            format!("{}{}", days, d_lbl)
        }
    } else if hours >= 1 {
        format!("{}{} {}{}", hours, h_lbl, mins, m_lbl)
    } else {
        format!("{}{}", mins, m_lbl)
    }
}

/// If a provider failed this time, keep its last good block from extras.json.
pub fn keep_good(dir: &Path, fresh: &str) -> String {
    let file = dir.join("extras.json");
    let Ok(old_bytes) = fs::read(&file) else {
        return fresh.to_string();
    };
    let old_text = strip_bom_utf8(&old_bytes);
    let Ok(mut n_val) = serde_json::from_str::<Value>(fresh) else {
        return fresh.to_string();
    };
    let Ok(o_val) = serde_json::from_str::<Value>(old_text.trim()) else {
        return fresh.to_string();
    };
    let (Some(n_obj), Some(o_obj)) = (n_val.as_object_mut(), o_val.as_object()) else {
        return fresh.to_string();
    };
    for k in ["agy", "go"] {
        let ok = n_obj
            .get(k)
            .and_then(|b| b.get("ok"))
            .and_then(|b| b.as_bool())
            .unwrap_or(false);
        if !ok {
            if let Some(old_blk) = o_obj.get(k) {
                n_obj.insert(k.to_string(), old_blk.clone());
            }
        }
    }
    n_val.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fixed mid-January timestamp aligned to a minute (no DST ambiguity anywhere).
    const BASE: i64 = 1_705_320_000;

    fn sample(offset_min: i64, used: i32, reset_unix: i64) -> QuotaSample {
        QuotaSample {
            at: BASE + offset_min * 60,
            used,
            reset: format_local_reset(reset_unix, false),
        }
    }

    #[test]
    fn forecast_steady_rise() {
        let reset = BASE + 5 * 3600;
        // 10% at t=0, 40% at t=30m -> 1% per min -> 60m left -> runs out at t=90m (< 300m reset)
        let hist = vec![
            sample(0, 10, reset),
            sample(15, 25, reset),
            sample(30, 40, reset),
        ];
        let got = forecast(&hist, BASE + 30 * 60);
        assert_eq!(got, Some(BASE + 90 * 60));
    }

    #[test]
    fn forecast_flat_returns_none() {
        let reset = BASE + 5 * 3600;
        let hist = vec![
            sample(0, 20, reset),
            sample(20, 20, reset),
            sample(40, 22, reset), // only +2 points (< 3)
        ];
        assert_eq!(forecast(&hist, BASE + 40 * 60), None);
    }

    #[test]
    fn forecast_too_little_data_returns_none() {
        let reset = BASE + 5 * 3600;
        // Only 1 reading
        assert_eq!(forecast(&[sample(0, 10, reset)], BASE), None);
        // 2 readings spanning only 10 min (< 15 min)
        let short = vec![sample(0, 10, reset), sample(10, 40, reset)];
        assert_eq!(forecast(&short, BASE + 10 * 60), None);
        // Readings older than 60 min (stale)
        let stale = vec![sample(0, 10, reset), sample(20, 40, reset)];
        assert_eq!(forecast(&stale, BASE + 90 * 60), None);
    }

    #[test]
    fn forecast_window_reset_in_middle() {
        let old_reset = BASE + 2 * 3600;
        let new_reset = BASE + 7 * 3600;
        // Window reset by reset string change + usage drop
        let hist = vec![
            sample(0, 60, old_reset),
            sample(30, 95, old_reset),
            sample(40, 10, new_reset),
            sample(60, 40, new_reset), // +30 in 20m = 1.5%/m -> 60% left = 40m -> t=100m
        ];
        let got = forecast(&hist, BASE + 60 * 60);
        assert_eq!(got, Some(BASE + 100 * 60));

        // Window reset with only 1 reading after reset -> None (must not blend old window)
        let hist_one_after = vec![
            sample(0, 20, old_reset),
            sample(20, 50, old_reset),
            sample(30, 10, new_reset),
        ];
        assert_eq!(forecast(&hist_one_after, BASE + 30 * 60), None);

        // Usage drop with same reset string also starts a new window
        let hist_drop = vec![
            sample(0, 80, new_reset),
            sample(10, 10, new_reset),
            sample(30, 40, new_reset), // +30 in 20m -> 40m left -> t=70m
        ];
        assert_eq!(forecast(&hist_drop, BASE + 30 * 60), Some(BASE + 70 * 60));
    }

    #[test]
    fn forecast_run_out_after_reset_returns_none() {
        let reset = BASE + 2 * 3600; // resets at t=120m
        // +5% in 30m -> 1% per 6m -> 85% left = 510m -> t=540m (way after t=120m reset)
        let hist = vec![sample(0, 10, reset), sample(30, 15, reset)];
        assert_eq!(forecast(&hist, BASE + 30 * 60), None);
    }

    #[test]
    fn forecast_uses_only_last_60_min() {
        let reset = BASE + 5 * 3600;
        // Slow from t=0..60, fast from t=60..90: at now=90, window is t>=30
        let hist = vec![
            sample(0, 0, reset),
            sample(30, 10, reset),
            sample(90, 70, reset), // +60 in 60m = 1%/m -> 30m left -> t=120m
        ];
        assert_eq!(forecast(&hist, BASE + 90 * 60), Some(BASE + 120 * 60));
    }

    #[test]
    fn push_history_caps_and_drops_earlier_window() {
        let r1 = format_local_reset(BASE + 5 * 3600, false);
        let r2 = format_local_reset(BASE + 10 * 3600, false);
        let mut h = Vec::new();
        for i in 0..80 {
            assert!(push_history(&mut h, BASE + i * 60, (i as i32).min(99), &r1));
        }
        assert_eq!(h.len(), MAX_HISTORY);
        assert_eq!(h[0].at, BASE + 16 * 60);
        // Duplicate last entry is ignored
        assert!(!push_history(&mut h, BASE + 79 * 60, 79, &r1));
        // New reset clears earlier window
        assert!(push_history(&mut h, BASE + 85 * 60, 5, &r2));
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].used, 5);
    }
}
