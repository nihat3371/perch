#![windows_subsystem = "windows"]

mod draw;
mod hook;
mod lang;
mod pty;
mod quota;
mod readers;
mod scene;
mod status;
mod time_util;
mod window;

use std::path::PathBuf;
use std::ptr::null;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::SetProcessDPIAware;

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = exe_dir();

    if let Some(first) = args.first().map(|s| s.as_str()) {
        match first {
            "--hook" => std::process::exit(hook::run(&dir)),
            "--status" => std::process::exit(status::run(&dir)),
            "--probe" if args.len() >= 3 => {
                std::process::exit(readers::probe(&dir, &args[1], &args[2]))
            }
            "--lang" if args.len() >= 2 => {
                lang::save(args[1] == "tr");
                std::process::exit(0);
            }
            _ => {}
        }
    }

    lang::load();
    unsafe {
        SetProcessDPIAware();
    }

    if let Some(first) = args.first().map(|s| s.as_str()) {
        if first == "--quick" {
            window::quick_read(&dir);
            std::process::exit(0);
        }
        if first == "--shot" && args.len() >= 2 {
            lang::set_tr(args.get(2).is_some_and(|s| s == "tr"));
            std::process::exit(draw::render_shots(&dir, &args[1]));
        }
    }

    // Single-instance mutex (same name as C# Perch)
    let mutex_name = lang::to_wide("PerchTaskbarClaude");
    let h_mutex = unsafe { CreateMutexW(null(), 1, mutex_name.as_ptr()) };
    if h_mutex.is_null() {
        std::process::exit(0);
    }
    let already = unsafe { GetLastError() == ERROR_ALREADY_EXISTS };
    if already {
        unsafe {
            CloseHandle(h_mutex);
        }
        std::process::exit(0);
    }

    let code = window::run(dir);
    unsafe {
        CloseHandle(h_mutex);
    }
    std::process::exit(code);
}
