//! Windows: starts a space inside an AppContainer, the sandbox Windows uses for Store apps and
//! for Chromium's renderers. The container has its own identity (a SID): it can only open files
//! whose permissions name it, so Spaces grants it the space's folder (read-write) and the
//! runtimes (read and execute) and nothing else. Without the internet permission it gets no
//! network capability. The process and everything it starts live in a job that dies with it.
//!
//! Not tested on a real Windows computer yet (only built and unit-tested in CI): if the
//! container can't start, Spaces says so and suggests Settings → Isolation → Docker.

#![cfg(windows)]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::FromRawHandle;
use std::path::Path;

use anyhow::{anyhow, bail, Result};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSidToSidW, GetNamedSecurityInfoW, SetEntriesInAclW, SetNamedSecurityInfoW,
    EXPLICIT_ACCESS_W, GRANT_ACCESS, SE_FILE_OBJECT, TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN, TRUSTEE_W,
};
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, PSID, SECURITY_ATTRIBUTES, SECURITY_CAPABILITIES,
    SID_AND_ATTRIBUTES, SUB_CONTAINERS_AND_OBJECTS_INHERIT,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
    InitializeProcThreadAttributeList, ResumeThread, UpdateProcThreadAttribute,
    WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, INFINITE, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
    STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

use crate::sandbox::Launch;

const GENERIC_ALL: u32 = 0x1000_0000;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_EXECUTE: u32 = 0x2000_0000;
const ERROR_ALREADY_EXISTS_HR: i32 = 0x800700B7u32 as i32;

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Quotes one argument for a Windows command line (the rules `CommandLineToArgvW` reads).
pub fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.chars().any(|c| matches!(c, ' ' | '\t' | '\n' | '"')) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

/// The container's SID (created the first time).
unsafe fn container_sid(name: &str) -> Result<PSID> {
    let n = wide(OsStr::new(name));
    let display = wide(OsStr::new("Spaces"));
    let mut sid: PSID = std::ptr::null_mut();
    let hr = CreateAppContainerProfile(
        n.as_ptr(),
        display.as_ptr(),
        display.as_ptr(),
        std::ptr::null(),
        0,
        &mut sid,
    );
    if hr == ERROR_ALREADY_EXISTS_HR {
        let hr = DeriveAppContainerSidFromAppContainerName(n.as_ptr(), &mut sid);
        if hr < 0 {
            bail!("no pude leer el AppContainer (0x{hr:08x})");
        }
    } else if hr < 0 {
        bail!("no pude crear el AppContainer (0x{hr:08x})");
    }
    Ok(sid)
}

/// Adds an allow entry for `sid` to a file or folder (inherited by everything inside).
unsafe fn grant(path: &Path, sid: PSID, mask: u32) -> Result<()> {
    let p = wide(path.as_os_str());
    let mut old: *mut ACL = std::ptr::null_mut();
    let mut sd = std::ptr::null_mut();
    let r = GetNamedSecurityInfoW(
        p.as_ptr(),
        SE_FILE_OBJECT,
        DACL_SECURITY_INFORMATION,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        &mut old,
        std::ptr::null_mut(),
        &mut sd,
    );
    if r != 0 {
        bail!("no pude leer los permisos de {} ({r})", path.display());
    }
    let ea = EXPLICIT_ACCESS_W {
        grfAccessPermissions: mask,
        grfAccessMode: GRANT_ACCESS,
        grfInheritance: SUB_CONTAINERS_AND_OBJECTS_INHERIT,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: std::ptr::null_mut(),
            MultipleTrusteeOperation: 0,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_UNKNOWN,
            ptstrName: sid as *mut u16,
        },
    };
    let mut new: *mut ACL = std::ptr::null_mut();
    let r = SetEntriesInAclW(1, &ea, old, &mut new);
    if r != 0 {
        LocalFree(sd as _);
        bail!("no pude preparar los permisos de {} ({r})", path.display());
    }
    let r = SetNamedSecurityInfoW(
        p.as_ptr() as *mut u16,
        SE_FILE_OBJECT,
        DACL_SECURITY_INFORMATION,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        new,
        std::ptr::null(),
    );
    LocalFree(new as _);
    LocalFree(sd as _);
    if r != 0 {
        bail!("no pude dar permiso sobre {} ({r})", path.display());
    }
    Ok(())
}

unsafe fn string_sid(s: &str) -> Result<PSID> {
    let w = wide(OsStr::new(s));
    let mut sid: PSID = std::ptr::null_mut();
    if ConvertStringSidToSidW(w.as_ptr(), &mut sid) == 0 {
        bail!("SID inválido {s}");
    }
    Ok(sid)
}

/// A pipe: (parent end, child end). Only the child end is inheritable.
unsafe fn pipe(child_reads: bool) -> Result<(HANDLE, HANDLE)> {
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: 1,
    };
    let mut r: HANDLE = std::ptr::null_mut();
    let mut w: HANDLE = std::ptr::null_mut();
    if CreatePipe(&mut r, &mut w, &sa, 0) == 0 {
        bail!("CreatePipe falló ({})", GetLastError());
    }
    let (parent, child) = if child_reads { (w, r) } else { (r, w) };
    SetHandleInformation(parent, HANDLE_FLAG_INHERIT, 0);
    Ok((parent, child))
}

/// A process running in an AppContainer.
pub struct AcChild {
    process: HANDLE,
    job: HANDLE,
    pub pid: u32,
}

unsafe impl Send for AcChild {}
unsafe impl Sync for AcChild {}

impl AcChild {
    /// Kills the process and everything it started.
    pub fn kill(&self) {
        unsafe {
            TerminateJobObject(self.job, 1);
        }
    }

    /// Waits for the exit code (blocking: call from a blocking thread).
    pub fn wait_blocking(&self) -> i32 {
        unsafe {
            if WaitForSingleObject(self.process, INFINITE) != WAIT_OBJECT_0 {
                return 1;
            }
            let mut code = 1u32;
            GetExitCodeProcess(self.process, &mut code);
            code as i32
        }
    }
}

impl Drop for AcChild {
    fn drop(&mut self) {
        unsafe {
            TerminateJobObject(self.job, 1);
            CloseHandle(self.process);
            CloseHandle(self.job);
        }
    }
}

pub type Pipes = (std::fs::File, std::fs::File, std::fs::File);

/// Starts `l` inside its AppContainer. Returns the child and (stdin, stdout, stderr).
pub fn spawn(l: &Launch) -> Result<(AcChild, Pipes)> {
    let ac = l
        .appcontainer
        .as_ref()
        .ok_or_else(|| anyhow!("falta la configuración del AppContainer"))?;
    unsafe {
        let sid = container_sid(&ac.name)?;
        for p in &ac.rw {
            grant(p, sid, GENERIC_ALL)?;
        }
        for p in &ac.ro {
            if p.exists() {
                grant(p, sid, GENERIC_READ | GENERIC_EXECUTE)?;
            }
        }
        // internetClient + privateNetworkClientServer only with the internet permission.
        let mut caps: Vec<SID_AND_ATTRIBUTES> = vec![];
        let mut cap_sids: Vec<PSID> = vec![];
        if ac.network {
            for s in ["S-1-15-3-1", "S-1-15-3-3"] {
                let c = string_sid(s)?;
                cap_sids.push(c);
                caps.push(SID_AND_ATTRIBUTES {
                    Sid: c,
                    Attributes: 0x4, // SE_GROUP_ENABLED
                });
            }
        }
        let mut sc = SECURITY_CAPABILITIES {
            AppContainerSid: sid,
            Capabilities: if caps.is_empty() {
                std::ptr::null_mut()
            } else {
                caps.as_mut_ptr()
            },
            CapabilityCount: caps.len() as u32,
            Reserved: 0,
        };

        let (in_parent, in_child) = pipe(true)?;
        let (out_parent, out_child) = pipe(false)?;
        let (err_parent, err_child) = pipe(false)?;
        let mut handles = [in_child, out_child, err_child];

        let mut size: usize = 0;
        InitializeProcThreadAttributeList(std::ptr::null_mut(), 2, 0, &mut size);
        let mut buf = vec![0u8; size];
        let list = buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        if InitializeProcThreadAttributeList(list, 2, 0, &mut size) == 0 {
            bail!(
                "InitializeProcThreadAttributeList falló ({})",
                GetLastError()
            );
        }
        let ok1 = UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
            &mut sc as *mut _ as *const _,
            std::mem::size_of::<SECURITY_CAPABILITIES>(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        let ok2 = UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            handles.as_mut_ptr() as *const _,
            std::mem::size_of_val(&handles),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        if ok1 == 0 || ok2 == 0 {
            DeleteProcThreadAttributeList(list);
            bail!("UpdateProcThreadAttribute falló ({})", GetLastError());
        }

        let mut si: STARTUPINFOEXW = std::mem::zeroed();
        si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput = in_child;
        si.StartupInfo.hStdOutput = out_child;
        si.StartupInfo.hStdError = err_child;
        si.lpAttributeList = list;

        let mut cmdline = quote(&l.program.to_string_lossy());
        for a in &l.args {
            cmdline.push(' ');
            cmdline.push_str(&quote(a));
        }
        let mut cmd_w = wide(OsStr::new(&cmdline));
        let mut env_sorted = l.env.clone();
        env_sorted.sort_by_key(|a| a.0.to_uppercase());
        let mut env_w: Vec<u16> = vec![];
        for (k, v) in &env_sorted {
            env_w.extend(OsStr::new(&format!("{k}={v}")).encode_wide());
            env_w.push(0);
        }
        env_w.push(0);
        let cwd = wide(l.cwd.as_os_str());
        let app = wide(l.program.as_os_str());
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessW(
            app.as_ptr(),
            cmd_w.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT
                | CREATE_UNICODE_ENVIRONMENT
                | CREATE_NO_WINDOW
                | CREATE_SUSPENDED,
            env_w.as_ptr() as *const _,
            cwd.as_ptr(),
            &si.StartupInfo,
            &mut pi,
        );
        let err = GetLastError();
        DeleteProcThreadAttributeList(list);
        for h in [in_child, out_child, err_child] {
            CloseHandle(h);
        }
        for c in cap_sids {
            LocalFree(c as _);
        }
        if ok == 0 {
            for h in [in_parent, out_parent, err_parent] {
                CloseHandle(h);
            }
            bail!("no pude iniciar el space en el AppContainer (error {err})");
        }
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() || job == INVALID_HANDLE_VALUE {
            bail!("CreateJobObject falló");
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        AssignProcessToJobObject(job, pi.hProcess);
        ResumeThread(pi.hThread);
        CloseHandle(pi.hThread);
        let child = AcChild {
            process: pi.hProcess,
            job,
            pid: pi.dwProcessId,
        };
        let pipes = (
            std::fs::File::from_raw_handle(in_parent as _),
            std::fs::File::from_raw_handle(out_parent as _),
            std::fs::File::from_raw_handle(err_parent as _),
        );
        Ok((child, pipes))
    }
}

#[cfg(test)]
mod tests {
    use super::quote;
    use crate::sandbox::{AppContainer, Launch};
    use std::io::Read;

    /// Runs `cmd /c type <file>` inside an AppContainer that may only use `space`.
    fn type_file(space: &std::path::Path, file: &std::path::Path) -> String {
        let cmd =
            std::env::var("ComSpec").unwrap_or_else(|_| "C:\\Windows\\System32\\cmd.exe".into());
        // Without LOCALAPPDATA Windows can't start an AppContainer (error 203); `sandbox::env`
        // always sets it.
        let env = [
            "SystemRoot",
            "SystemDrive",
            "WINDIR",
            "PATHEXT",
            "ComSpec",
            "LOCALAPPDATA",
        ]
        .iter()
        .filter_map(|k| std::env::var(k).ok().map(|v| (k.to_string(), v)))
        .collect();
        let l = Launch {
            program: cmd.into(),
            args: vec![
                "/c".into(),
                "type".into(),
                file.to_string_lossy().into_owned(),
            ],
            env,
            cwd: space.to_path_buf(),
            appcontainer: Some(AppContainer {
                name: format!("spaces.test.{}", std::process::id()),
                rw: vec![space.to_path_buf()],
                ro: vec![],
                network: false,
            }),
            ..Default::default()
        };
        let (child, (_i, mut o, mut e)) = super::spawn(&l).expect("spawn in AppContainer");
        let mut out = String::new();
        let _ = o.read_to_string(&mut out);
        let mut err = String::new();
        let _ = e.read_to_string(&mut err);
        child.wait_blocking();
        out + &err
    }

    /// The real check of the Windows isolation (needs Windows; CI runs it with `--ignored`).
    #[test]
    #[ignore]
    fn appcontainer_sees_only_its_folder() {
        let space = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::fs::write(space.path().join("mine.txt"), "MINE-OK").unwrap();
        std::fs::write(other.path().join("secret.txt"), "TOP-SECRET").unwrap();
        let inside = type_file(space.path(), &space.path().join("mine.txt"));
        assert!(
            inside.contains("MINE-OK"),
            "can't read its own folder: {inside}"
        );
        let outside = type_file(space.path(), &other.path().join("secret.txt"));
        assert!(
            !outside.contains("TOP-SECRET"),
            "read a file outside its folder"
        );
    }

    #[test]
    fn quoting() {
        assert_eq!(quote("abc"), "abc");
        assert_eq!(quote("a b"), "\"a b\"");
        assert_eq!(quote(""), "\"\"");
        assert_eq!(quote("a\"b"), "\"a\\\"b\"");
        assert_eq!(quote("C:\\dir with space\\"), "\"C:\\dir with space\\\\\"");
    }
}
