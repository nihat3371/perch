use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
};

static TR: AtomicBool = AtomicBool::new(false);

pub const MONTHS_EN: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const MONTHS_TR: [&str; 12] = [
    "Oca", "Şub", "Mar", "Nis", "May", "Haz", "Tem", "Ağu", "Eyl", "Eki", "Kas", "Ara",
];

pub fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

pub fn is_tr() -> bool {
    TR.load(Ordering::Relaxed)
}

pub fn set_tr(tr: bool) {
    TR.store(tr, Ordering::Relaxed);
}

pub fn t<'a>(en: &'a str, tr: &'a str) -> &'a str {
    if is_tr() { tr } else { en }
}

pub fn pct(n: i32) -> String {
    if is_tr() {
        format!("%{}", n)
    } else {
        format!("{}%", n)
    }
}

pub fn months(s: &str) -> String {
    if !is_tr() {
        return s.to_string();
    }
    let mut out = s.to_string();
    for i in 0..12 {
        out = out.replace(MONTHS_EN[i], MONTHS_TR[i]);
    }
    out
}

pub fn load() -> bool {
    let old = is_tr();
    let mut new_tr = false;
    let subkey = to_wide("Software\\Perch");
    let valname = to_wide("Lang");
    unsafe {
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) == ERROR_SUCCESS {
            let mut ty: u32 = 0;
            let mut buf = [0u16; 32];
            let mut cb = (buf.len() * 2) as u32;
            if RegQueryValueExW(
                hkey,
                valname.as_ptr(),
                null_mut(),
                &mut ty,
                buf.as_mut_ptr() as *mut u8,
                &mut cb,
            ) == ERROR_SUCCESS
                && ty == REG_SZ
            {
                let len = (cb as usize / 2).min(buf.len());
                let slice = &buf[..len];
                let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
                if let Ok(val) = String::from_utf16(&slice[..end]) {
                    new_tr = val == "tr";
                }
            }
            RegCloseKey(hkey);
        }
    }
    set_tr(new_tr);
    old != new_tr
}

pub fn save(tr: bool) {
    let subkey = to_wide("Software\\Perch");
    let valname = to_wide("Lang");
    let data = to_wide(if tr { "tr" } else { "en" });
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
        ) == ERROR_SUCCESS
        {
            RegSetValueExW(
                hkey,
                valname.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr() as *const u8,
                (data.len() * 2) as u32,
            );
            RegCloseKey(hkey);
        }
    }
    set_tr(tr);
}
