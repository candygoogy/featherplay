//! Keep a handle from checking the image to waiting for exit. A PID alone can
//! be reused, and a name alone could belong to a second, portable copy.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    ERROR_NO_MORE_FILES, HANDLE, LPARAM, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ENDSESSION_CLOSEAPP, FindWindowExW, GetWindowThreadProcessId, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, WM_ENDSESSION, WM_QUERYENDSESSION,
};
use windows::core::{HSTRING, PWSTR};

use crate::session_end;

pub(super) fn close(player: &Path) -> Result<(), String> {
    for (pid, process) in running(&[player])? {
        let mut deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if ask_to_save(pid, deadline) {
                // Transport::stop allows 12 seconds and last() gives writes three more.
                deadline = Instant::now() + Duration::from_secs(16);
                break;
            }
            // A starting player may not have created its window yet.
            // SAFETY: this is the same open, path-checked process handle.
            let status = unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), 150) };
            if status != WAIT_TIMEOUT {
                break;
            }
        }
        wait_or_end(&process, deadline)?;
    }
    Ok(())
}

pub(super) fn stop_helpers(sidecars: &Path) -> Result<(), String> {
    for (_, process) in running(&[&sidecars.join("deno.exe"), &sidecars.join("yt-dlp.exe")])? {
        wait_or_end(&process, Instant::now())?;
    }
    Ok(())
}

fn running(paths: &[&Path]) -> Result<Vec<(u32, OwnedHandle)>, String> {
    let mut found = Vec::new();
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: this process snapshot is owned until enumeration finishes.
    let snapshot =
        unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.map_err(|e| e.to_string())?;
    // SAFETY: a newly owned handle from CreateToolhelp32Snapshot.
    let _snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot.0) };
    // SAFETY: a live snapshot and a correctly sized record.
    unsafe { Process32FirstW(snapshot, &mut entry) }.map_err(|e| e.to_string())?;
    loop {
        let pid = entry.th32ProcessID;
        let end = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = OsString::from_wide(&entry.szExeFile[..end]);
        if pid != std::process::id()
            && paths.iter().any(|path| {
                path.file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case(&name))
            })
            && let Some(process) = matching_process(pid, paths)
        {
            found.push((pid, process));
        }
        // SAFETY: same snapshot and record as above.
        if let Err(e) = unsafe { Process32NextW(snapshot, &mut entry) } {
            if e.code() == ERROR_NO_MORE_FILES.to_hresult() {
                return Ok(found);
            }
            return Err(e.to_string());
        }
    }
}

fn matching_process(pid: u32, paths: &[&Path]) -> Option<OwnedHandle> {
    let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
    // SAFETY: no handle inheritance, and ownership transfers to OwnedHandle.
    let handle = unsafe { OpenProcess(rights, false, pid) }.ok()?;
    // SAFETY: the single owner of the handle just opened.
    let process = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    let mut image = vec![0u16; 32768];
    let mut len = image.len() as u32;
    // SAFETY: the handle stays open and len gives the buffer's size in WCHARs.
    unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(image.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()?;
    let path = OsString::from_wide(&image[..len as usize]);
    let image = Path::new(&path).canonicalize().ok()?;
    paths
        .iter()
        .any(|p| super::regular_file(p) && p.canonicalize().is_ok_and(|f| f == image))
        .then_some(process)
}

fn remaining(deadline: Instant) -> u32 {
    deadline
        .saturating_duration_since(Instant::now())
        .as_millis() as u32
}

fn ask_to_save(player: u32, deadline: Instant) -> bool {
    let class = HSTRING::from(session_end::CLASS);
    let title = HSTRING::from(session_end::TITLE);
    let mut after = None;
    // SAFETY: live strings, and either no previous window or one found below.
    while let Ok(hwnd) = unsafe { FindWindowExW(None, after, &class, &title) } {
        if remaining(deadline) == 0 {
            break;
        }
        after = Some(hwnd);
        for (msg, ending) in [(WM_QUERYENDSESSION, 0), (WM_ENDSESSION, 1)] {
            let mut pid = 0;
            // SAFETY: a stale HWND fails and leaves the PID unmatched.
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
            if pid != player {
                break;
            }
            // WM_ENDSESSION itself can wait five seconds for saved().
            let timeout = if ending == 1 {
                6000
            } else {
                remaining(deadline).max(1)
            };
            // SAFETY: both messages take only integer parameters and no output buffer.
            let reply = unsafe {
                SendMessageTimeoutW(
                    hwnd,
                    msg,
                    WPARAM(ending),
                    LPARAM(ENDSESSION_CLOSEAPP as isize),
                    SMTO_ABORTIFHUNG,
                    timeout,
                    None,
                )
            };
            if reply.0 == 0 {
                break;
            }
            if ending == 1 {
                return true;
            }
        }
    }
    false
}

fn wait_or_end(process: &OwnedHandle, deadline: Instant) -> Result<(), String> {
    let handle = HANDLE(process.as_raw_handle());
    // SAFETY: each call uses the same open, path-checked process handle.
    unsafe {
        match WaitForSingleObject(handle, remaining(deadline)) {
            WAIT_OBJECT_0 => return Ok(()),
            WAIT_TIMEOUT => {
                // It may already be exiting when TerminateProcess gets here.
                let _ = TerminateProcess(handle, 1);
                if WaitForSingleObject(handle, 5000) == WAIT_OBJECT_0 {
                    return Ok(());
                }
            }
            _ => {}
        }
    }
    Err("could not close the installed program".into())
}
