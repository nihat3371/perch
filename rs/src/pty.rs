use std::collections::BTreeMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::Console::{ClosePseudoConsole, CreatePseudoConsole, COORD, HPCON};
use windows_sys::Win32::System::IO::CancelIoEx;
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::StationsAndDesktops::{CloseDesktop, CreateDesktopW, HDESK};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, InitializeProcThreadAttributeList,
    TerminateProcess, UpdateProcThreadAttribute, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, IDLE_PRIORITY_CLASS, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

use crate::lang::to_wide;

struct SendHandle(HANDLE);
unsafe impl Send for SendHandle {}

pub struct Pty {
    h_pc: HPCON,
    in_write: HANDLE,
    out_read: HANDLE,
    h_proc: HANDLE,
    h_thread: HANDLE,
    buf: Arc<Mutex<String>>,
    reader: Option<JoinHandle<()>>,
    killed: bool,
    desk: HDESK,
}

impl Pty {
    pub fn start(
        exe: &str,
        args: &str,
        cwd: Option<&str>,
        extra_env: &[(&str, &str)],
        cols: i16,
        rows: i16,
        hidden: bool,
    ) -> Result<Self, String> {
        unsafe {
            let mut in_read: HANDLE = null_mut();
            let mut in_write: HANDLE = null_mut();
            let mut out_read: HANDLE = null_mut();
            let mut out_write: HANDLE = null_mut();

            if CreatePipe(&mut in_read, &mut in_write, null(), 0) == 0 {
                return Err("CreatePipe(in) failed".into());
            }
            if CreatePipe(&mut out_read, &mut out_write, null(), 0) == 0 {
                CloseHandle(in_read);
                CloseHandle(in_write);
                return Err("CreatePipe(out) failed".into());
            }

            let mut h_pc: HPCON = 0;
            let size = COORD { X: cols, Y: rows };
            let hr = CreatePseudoConsole(size, in_read, out_write, 0, &mut h_pc);
            // ConPTY owns duplicates of child-side ends; close ours regardless.
            CloseHandle(in_read);
            CloseHandle(out_write);
            if hr != 0 {
                CloseHandle(in_write);
                CloseHandle(out_read);
                return Err(format!("CreatePseudoConsole failed: 0x{:08X}", hr));
            }

            let mut attr_size: usize = 0;
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut attr_size);
            let mut attr_buf = vec![0u8; attr_size.max(64)];
            let attr_list = attr_buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
            if InitializeProcThreadAttributeList(attr_list, 1, 0, &mut attr_size) == 0 {
                ClosePseudoConsole(h_pc);
                CloseHandle(in_write);
                CloseHandle(out_read);
                return Err("InitializeProcThreadAttributeList failed".into());
            }

            if UpdateProcThreadAttribute(
                attr_list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                h_pc as *const c_void,
                size_of::<HPCON>(),
                null_mut(),
                null_mut(),
            ) == 0
            {
                DeleteProcThreadAttributeList(attr_list);
                ClosePseudoConsole(h_pc);
                CloseHandle(in_write);
                CloseHandle(out_read);
                return Err("UpdateProcThreadAttribute failed".into());
            }

            let mut si: STARTUPINFOEXW = std::mem::zeroed();
            si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            // Prevent child from inheriting parent's redirected stdout/stderr pipes
            si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            si.StartupInfo.hStdInput = null_mut();
            si.StartupInfo.hStdOutput = null_mut();
            si.StartupInfo.hStdError = null_mut();
            si.lpAttributeList = attr_list;

            // A hidden desktop per read: one kept for Perch's lifetime was found gone after some hours,
            // and every child that needs user32 (agy) then failed to start on it.
            let mut desk_w = to_wide("PerchProbe");
            let desk = if hidden {
                CreateDesktopW(desk_w.as_ptr(), null(), null(), 0, 0x1000_0000, null())
            } else {
                null_mut()
            };
            if hidden && desk.is_null() {
                DeleteProcThreadAttributeList(attr_list);
                ClosePseudoConsole(h_pc);
                CloseHandle(in_write);
                CloseHandle(out_read);
                return Err("CreateDesktop failed".into());
            }
            if !desk.is_null() {
                si.StartupInfo.lpDesktop = desk_w.as_mut_ptr();
            }

            let env_block = build_env_block(extra_env);
            let exe_w = to_wide(exe);
            let cmd = if args.is_empty() {
                format!("\"{}\"", exe)
            } else {
                format!("\"{}\" {}", exe, args)
            };
            let mut cmd_w = to_wide(&cmd);
            let cwd_w = cwd.map(to_wide);
            let cwd_ptr = cwd_w.as_ref().map_or(null(), |v| v.as_ptr());

            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let ok = CreateProcessW(
                exe_w.as_ptr(),
                cmd_w.as_mut_ptr(),
                null(),
                null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | IDLE_PRIORITY_CLASS,
                env_block.as_ptr() as *const c_void,
                cwd_ptr,
                &si.StartupInfo,
                &mut pi,
            );
            DeleteProcThreadAttributeList(attr_list);

            if ok == 0 {
                if !desk.is_null() {
                    CloseDesktop(desk);
                }
                ClosePseudoConsole(h_pc);
                CloseHandle(in_write);
                CloseHandle(out_read);
                return Err("CreateProcessW failed".into());
            }

            let buf = Arc::new(Mutex::new(String::new()));
            let buf_clone = Arc::clone(&buf);
            let read_handle = SendHandle(out_read);
            let reader = thread::spawn(move || drain_loop(read_handle, buf_clone));

            Ok(Pty {
                h_pc,
                in_write,
                out_read,
                h_proc: pi.hProcess,
                h_thread: pi.hThread,
                buf,
                reader: Some(reader),
                killed: false,
                desk,
            })
        }
    }

    pub fn text(&self) -> String {
        self.buf.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn clear(&self) {
        if let Ok(mut g) = self.buf.lock() {
            g.clear();
        }
    }

    pub fn write(&self, s: &str) {
        if s.is_empty() || self.killed || self.in_write.is_null() {
            return;
        }
        let data = s.as_bytes();
        let mut off = 0usize;
        unsafe {
            while off < data.len() {
                let mut written: u32 = 0;
                let ok = WriteFile(
                    self.in_write,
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

    pub fn kill(&mut self) {
        if self.killed {
            return;
        }
        self.killed = true;
        unsafe {
            if !self.h_proc.is_null() {
                TerminateProcess(self.h_proc, 1);
            }
            if self.h_pc != 0 {
                ClosePseudoConsole(self.h_pc);
                self.h_pc = 0;
            }
            if !self.in_write.is_null() {
                CloseHandle(self.in_write);
                self.in_write = null_mut();
            }
            if let Some(handle) = self.reader.take() {
                let deadline = Instant::now() + Duration::from_millis(500);
                while !handle.is_finished() && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(10));
                }
                if !handle.is_finished() && !self.out_read.is_null() {
                    CancelIoEx(self.out_read, null());
                }
                let _ = handle.join();
            }
            if !self.out_read.is_null() {
                CloseHandle(self.out_read);
                self.out_read = null_mut();
            }
            if !self.h_proc.is_null() {
                CloseHandle(self.h_proc);
                self.h_proc = null_mut();
            }
            if !self.h_thread.is_null() {
                CloseHandle(self.h_thread);
                self.h_thread = null_mut();
            }
            if !self.desk.is_null() {
                CloseDesktop(self.desk);
                self.desk = null_mut();
            }
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.kill();
    }
}

fn build_env_block(extra_env: &[(&str, &str)]) -> Vec<u16> {
    // Keyed by lowercase name to deduplicate case-insensitively and keep sorted order
    let mut map: BTreeMap<String, (Vec<u16>, Vec<u16>)> = BTreeMap::new();
    for (k, v) in std::env::vars_os() {
        let k_low = k.to_string_lossy().to_lowercase();
        if k_low.is_empty() {
            continue;
        }
        let kw: Vec<u16> = k.encode_wide().collect();
        let vw: Vec<u16> = v.encode_wide().collect();
        map.insert(k_low, (kw, vw));
    }
    for &(k, v) in extra_env {
        if k.is_empty() {
            continue;
        }
        let k_low = k.to_lowercase();
        let kw: Vec<u16> = k.encode_utf16().collect();
        let vw: Vec<u16> = v.encode_utf16().collect();
        map.insert(k_low, (kw, vw));
    }
    let mut out = Vec::new();
    for (_, (kw, vw)) in map {
        out.extend_from_slice(&kw);
        out.push(b'=' as u16);
        out.extend_from_slice(&vw);
        out.push(0);
    }
    out.push(0);
    out
}

fn drain_loop(handle: SendHandle, dst: Arc<Mutex<String>>) {
    let h = handle.0;
    let mut raw = [0u8; 8192];
    let mut pending: Vec<u8> = Vec::new();
    loop {
        if h.is_null() {
            break;
        }
        let mut n: u32 = 0;
        let ok = unsafe { ReadFile(h, raw.as_mut_ptr(), raw.len() as u32, &mut n, null_mut()) };
        if ok == 0 || n == 0 {
            break;
        }
        pending.extend_from_slice(&raw[..n as usize]);
        let mut decoded = String::new();
        loop {
            match std::str::from_utf8(&pending) {
                Ok(s) => {
                    decoded.push_str(s);
                    pending.clear();
                    break;
                }
                Err(e) => {
                    let valid = e.valid_up_to();
                    if valid > 0 {
                        if let Ok(s) = std::str::from_utf8(&pending[..valid]) {
                            decoded.push_str(s);
                        }
                    }
                    if let Some(err_len) = e.error_len() {
                        decoded.push('\u{FFFD}');
                        pending.drain(..valid + err_len);
                    } else {
                        pending.drain(..valid);
                        break;
                    }
                }
            }
        }
        if !decoded.is_empty() {
            if let Ok(mut g) = dst.lock() {
                g.push_str(&decoded);
            }
        }
    }
}
