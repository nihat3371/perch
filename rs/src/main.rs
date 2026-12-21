#![windows_subsystem = "windows"]

mod accounts;
mod cast;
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
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::JobObjects::IsProcessInJob;
use windows_sys::Win32::System::Threading::{
    CreateMutexW, CreateProcessW, GetCurrentProcess, CREATE_BREAKAWAY_FROM_JOB, DETACHED_PROCESS,
    PROCESS_INFORMATION, STARTUPINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SetProcessDPIAware;

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Started from inside another app (an editor, an agent, a terminal), Perch belongs to that app's job
/// and Windows can end it together with that app. Step out of the job; when that is not allowed or
/// an outer job remains (jobs nest), let the Windows shell start Perch instead. True: another instance takes over.
fn leave_job(detached: bool) -> bool {
    unsafe {
        let mut inside = 0;
        if IsProcessInJob(GetCurrentProcess(), null_mut(), &mut inside) == 0 || inside == 0 {
            return false;
        }
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    if !detached
        && spawn(&format!("\"{}\" --detached", exe.display()), DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB)
    {
        return true;
    }
    // The shell does not pass our environment on. Once a minute at most, so this can never loop.
    let mark = std::env::temp_dir().join("perch-shell-start");
    let recent = std::fs::metadata(&mark).and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() < 60));
    if recent || std::env::var_os("PERCH_HOME").is_some() || std::fs::write(&mark, b"").is_err() {
        return false;
    }
    spawn(&format!("explorer.exe \"{}\"", exe.display()), 0)
}

fn spawn(cmd: &str, flags: u32) -> bool {
    unsafe {
        let mut cmd = lang::to_wide(cmd);
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        if CreateProcessW(null(), cmd.as_mut_ptr(), null(), null(), 0, flags, null(), null(), &si, &mut pi) == 0 {
            return false;
        }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        true
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = exe_dir();
    let mut data=dir.clone();
    if let Some(i)=args.iter().position(|a|a=="--profile"){
        let Some(name)=args.get(i+1) else {std::process::exit(2)};
        if name.is_empty()||name.len()>32||!name.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-'||c==b'_'){std::process::exit(2)}
        data=dir.join("profiles").join(format!("claude-{name}"));
        if std::fs::create_dir_all(&data).is_err(){std::process::exit(2)}
    }

    if let Some(first) = args.first().map(|s| s.as_str()) {
        match first {
            "--hook" => std::process::exit(hook::run(&data)),
            "--status" => std::process::exit(status::run(&data)),
            "--doctor" => std::process::exit(accounts::diagnose(&dir)),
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
        if first == "--shot" && args.len() >= 2 {
            lang::set_tr(args.get(2).is_some_and(|s| s == "tr"));
            std::process::exit(draw::render_shots(&dir, &args[1], args.get(3).is_some_and(|s| s == "busy")));
        }
    }

    // Single-instance mutex (same name as C# Perch)
    let hidden = std::env::var_os("PERCH_HIDDEN").is_some(); // a test instance, see window::spot()
    let mutex_name = lang::to_wide(if hidden { "PerchTaskbarClaudeTest" } else { "PerchTaskbarClaude" });
    let mut h_mutex = unsafe { CreateMutexW(null(), 1, mutex_name.as_ptr()) };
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

    // Free the name first: the instance that takes over needs it
    let detached = args.first().is_some_and(|a| a == "--detached");
    if (args.is_empty() || detached) && !hidden {
        unsafe { CloseHandle(h_mutex) };
        if leave_job(detached) {
            return;
        }
        h_mutex = unsafe { CreateMutexW(null(), 1, mutex_name.as_ptr()) };
        if h_mutex.is_null() || unsafe { GetLastError() == ERROR_ALREADY_EXISTS } {
            return;
        }
    }

    let code = window::run(dir);
    unsafe {
        CloseHandle(h_mutex);
    }
    std::process::exit(code);
}
