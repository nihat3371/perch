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
