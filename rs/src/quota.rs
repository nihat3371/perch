use std::fs;
use std::path::Path;

use serde_json::Value;
use windows_sys::Win32::Foundation::SYSTEMTIME;

use crate::hook::strip_bom_utf8;
use crate::lang::{self, MONTHS_EN};
use crate::time_util::{
    add_local_day, format_local_reset, local_st_to_unix, now_unix_f64, now_unix_secs,
    round_half_to_even, unix_to_local_st,
};

#[derive(Clone, Debug)]
pub struct Quota {
    pub su: i32,
    pub wu: i32,
    pub sr: String,
    pub wr: String,
    pub at: i64,
    pub pool: Option<Box<Quota>>,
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
        })
    }

    pub fn load_extras(dir: &Path) -> Option<Quota> {
        let bytes = fs::read(dir.join("extras.json")).ok()?;
        let text = strip_bom_utf8(&bytes);
        let v: Value = serde_json::from_str(text.trim()).ok()?;
        let at = v.get("updated")?.as_f64()? as i64;

        let mut gemini: Option<Quota> = None;
        let mut claude_pool: Option<Quota> = None;
        let groups = v.get("agy")?.get("groups")?.as_array()?;
        for grp in groups {
            let Some(name) = grp.get("group").and_then(|x| x.as_str()) else {
                continue;
            };
            if name == "GEMINI MODELS" {
                gemini = Some(from_gauge(grp.get("five_hour"), grp.get("weekly"), at));
            } else if name.starts_with("CLAUDE") {
                claude_pool = Some(from_gauge(grp.get("five_hour"), grp.get("weekly"), at));
            }
        }
        if let (Some(ref mut gem), Some(pool)) = (&mut gemini, claude_pool) {
            gem.pool = Some(Box::new(pool));
        }
        gemini
    }

    /// Row 0 (5h) or 1 (week): its reset time has passed since this reading, so that window is fresh again.
    pub fn row_reset(&self, row: usize) -> bool {
        let r = if row == 0 { &self.sr } else { &self.wr };
        reset_at(r, self.at).is_some_and(|t| t <= now_unix_secs())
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
        // Reset texts are cut to the minute; one up to 5 min before the reading already passed, it is not tomorrow's.
        if t < from_unix - 300 {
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
        } else if t > from_unix + 200 * 86_400 {
            // "31 Dec 23:00" read on 1 Jan is last year's
            st.wYear -= 1;
            t = local_st_to_unix(&st)?;
        }
        return Some(t);
    }
    None
}

/// Countdown to a reset text, anchored at the reading time `at` (a past reset reads "now", never "tomorrow").
pub fn left_text(reset: &str, at: i64) -> String {
    let now_f = now_unix_f64();
    let Some(rt) = reset_at(reset, at) else {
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
    let ok = n_obj
        .get("agy")
        .and_then(|b| b.get("ok"))
        .and_then(|b| b.as_bool())
        .unwrap_or(false);
    if !ok {
        let err = n_obj.get("agy").and_then(|b| b.get("error")).cloned();
        n_obj.insert("last_error".to_string(), err.unwrap_or(Value::Null));
        if let Some(old_blk) = o_obj.get("agy") {
            n_obj.insert("agy".to_string(), old_blk.clone());
            // Reset times are stored as clock text anchored at "updated"; a new stamp on old data
            // would turn a reset that already passed into one tomorrow.
            if let Some(old_at) = o_obj.get("updated") {
                n_obj.insert("updated".to_string(), old_at.clone());
            }
        }
    }
    n_val.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_just_before_reading_is_not_tomorrow() {
        let at = crate::time_util::now_unix_secs();
        let just = crate::time_util::format_local_reset(at - 120, false);
        assert!(reset_at(&just, at).unwrap() <= at, "{just} read as tomorrow");
        let hour = crate::time_util::format_local_reset(at - 3600, false);
        assert!(reset_at(&hour, at).unwrap() > at, "{hour} should be tomorrow");
    }

    #[test]
    fn failed_read_keeps_old_stamp() {
        let dir = std::env::temp_dir().join(format!("perch-kg-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("extras.json"), r#"{"updated":100.0,"agy":{"ok":true,"groups":[1]}}"#).unwrap();
        let bad: Value = serde_json::from_str(&keep_good(&dir, r#"{"updated":900.0,"agy":{"ok":false,"groups":[]}}"#)).unwrap();
        assert_eq!(bad["updated"], 100.0);
        assert_eq!(bad["agy"]["groups"][0], 1);
        let good: Value = serde_json::from_str(&keep_good(&dir, r#"{"updated":900.0,"agy":{"ok":true,"groups":[2]}}"#)).unwrap();
        assert_eq!(good["updated"], 900.0);
        let _ = fs::remove_dir_all(&dir);
    }
}
