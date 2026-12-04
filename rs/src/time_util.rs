use std::ptr::null;
use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
use windows_sys::Win32::System::Time::{
    FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    TzSpecificLocalTimeToSystemTime,
};

use crate::lang::MONTHS_EN;

const EPOCH_DIFF_SECS: i64 = 11_644_473_600;

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn now_unix_f64() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn unix_to_filetime(unix_secs: i64) -> FILETIME {
    let ticks = ((unix_secs + EPOCH_DIFF_SECS).max(0) as u64).saturating_mul(10_000_000);
    FILETIME {
        dwLowDateTime: (ticks & 0xFFFF_FFFF) as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    }
}

fn filetime_to_unix(ft: FILETIME) -> i64 {
    let ticks = ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
    (ticks / 10_000_000) as i64 - EPOCH_DIFF_SECS
}

pub fn unix_to_local_st(unix_secs: i64) -> Option<SYSTEMTIME> {
    let ft = unix_to_filetime(unix_secs);
    let mut utc = unsafe { std::mem::zeroed() };
    let mut local = unsafe { std::mem::zeroed() };
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc) == 0 {
            return None;
        }
        if SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) == 0 {
            return None;
        }
    }
    Some(local)
}

pub fn local_st_to_unix(local: &SYSTEMTIME) -> Option<i64> {
    let mut utc = unsafe { std::mem::zeroed() };
    let mut ft = unsafe { std::mem::zeroed() };
    unsafe {
        if TzSpecificLocalTimeToSystemTime(null(), local, &mut utc) == 0 {
            return None;
        }
        if SystemTimeToFileTime(&utc, &mut ft) == 0 {
            return None;
        }
    }
    Some(filetime_to_unix(ft))
}

pub fn current_local_st() -> SYSTEMTIME {
    let mut st = unsafe { std::mem::zeroed() };
    unsafe {
        GetLocalTime(&mut st);
    }
    st
}

pub fn local_hour() -> u32 {
    current_local_st().wHour as u32
}

pub fn format_local_reset(unix_secs: i64, include_day: bool) -> String {
    let Some(st) = unix_to_local_st(unix_secs) else {
        return String::new();
    };
    let month_idx = (st.wMonth as usize).saturating_sub(1).min(11);
    if include_day {
        format!(
            "{} {} {:02}:{:02}",
            st.wDay, MONTHS_EN[month_idx], st.wHour, st.wMinute
        )
    } else {
        format!("{:02}:{:02}", st.wHour, st.wMinute)
    }
}

/// Returns (week_start_unix, week_end_unix) for Monday 00:00 UTC .. next Monday 00:00 UTC.
pub fn utc_week_bounds() -> (f64, f64) {
    let mut st = unsafe { std::mem::zeroed() };
    unsafe {
        GetSystemTime(&mut st);
    }
    let days_since_mon = (st.wDayOfWeek as i64 + 6) % 7;
    st.wHour = 0;
    st.wMinute = 0;
    st.wSecond = 0;
    st.wMilliseconds = 0;
    let mut ft = unsafe { std::mem::zeroed() };
    unsafe {
        SystemTimeToFileTime(&st, &mut ft);
    }
    let today_utc = filetime_to_unix(ft);
    let ws = today_utc - days_since_mon * 86_400;
    let we = ws + 7 * 86_400;
    (ws as f64, we as f64)
}

/// Returns unix timestamp for 1st of current local month 00:00:00.
pub fn local_month_start_unix() -> f64 {
    let mut st = current_local_st();
    st.wDay = 1;
    st.wHour = 0;
    st.wMinute = 0;
    st.wSecond = 0;
    st.wMilliseconds = 0;
    local_st_to_unix(&st).unwrap_or(0) as f64
}

pub fn add_local_day(st: &SYSTEMTIME) -> Option<SYSTEMTIME> {
    let mut ft = unsafe { std::mem::zeroed() };
    unsafe {
        if SystemTimeToFileTime(st, &mut ft) == 0 {
            return None;
        }
    }
    let ticks = (((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64))
        .saturating_add(86_400 * 10_000_000);
    let ft2 = FILETIME {
        dwLowDateTime: (ticks & 0xFFFF_FFFF) as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut out = unsafe { std::mem::zeroed() };
    unsafe {
        if FileTimeToSystemTime(&ft2, &mut out) == 0 {
            return None;
        }
    }
    Some(out)
}

pub fn round_half_away_from_zero(v: f64) -> i32 {
    v.round() as i32
}

pub fn round_half_to_even(v: f64) -> i32 {
    v.round_ties_even() as i32
}
