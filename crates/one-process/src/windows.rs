// SPDX-License-Identifier: AGPL-3.0-or-later

//! Windows: the name is a mutex, and a window nobody sees takes what later
//! starts send it.

use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, FindWindowW, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW,
    GetWindowThreadProcessId, MSG, PostMessageW, PostQuitMessage, RegisterClassExW, SMTO_NORMAL,
    SendMessageTimeoutW, SetWindowLongPtrW, UnregisterClassW, WM_APP, WM_COPYDATA, WM_DESTROY,
    WM_NCCREATE, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};

use super::{Claim, Heard, Start};

/// The folder and the arguments with a NUL between each.
const SENT: usize = 1543;
/// The same with `|`, and a NUL at the end, as older versions sent it.
const SENT_BEFORE: usize = 1542;

/// Asks the window to go: only its own thread can close it.
const GO: u32 = WM_APP + 1;

/// The other process may have its hands full.
const ANSWER_MS: u32 = 5_000;

pub struct Held {
    mutex: HANDLE,
    window: HWND,
    thread: Option<JoinHandle<()>>,
}

// SAFETY: a handle and a window's number, which any thread may use as it is
// used here: closed once, and posted to
unsafe impl Send for Held {}

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: both are this process's own, made in `claim` and `listen`
        // and let go of only here
        unsafe {
            PostMessageW(self.window, GO, 0, 0);
            CloseHandle(self.mutex);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Names {
    mutex: Vec<u16>,
    class: Vec<u16>,
    window: Vec<u16>,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn claim(id: &str, own: &Start, heard: Heard) -> Claim {
    let names = Names {
        mutex: wide(&format!("{id}-sim")),
        class: wide(&format!("{id}-sic")),
        window: wide(&format!("{id}-siw")),
    };
    for _ in 0..2 {
        if let Some(mutex) = take(&names) {
            return match listen(names, heard) {
                Some((window, thread)) => Claim::First(super::Held(Held {
                    mutex,
                    window,
                    thread: Some(thread),
                })),
                None => {
                    // SAFETY: made just above, and used no more
                    unsafe { CloseHandle(mutex) };
                    Claim::Unknown
                }
            };
        }
        if hand_over(&names, own) {
            return Claim::Second;
        }
        // it was ending: the name may be free by now
    }
    Claim::Unknown
}

/// The mutex, `None` when another process has it.
fn take(names: &Names) -> Option<HANDLE> {
    // SAFETY: the name ends with a NUL and outlives the call
    let mutex = unsafe { CreateMutexW(null(), 1, names.mutex.as_ptr()) };
    // SAFETY: only reads what the call above left
    let there = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if there && !mutex.is_null() {
        // SAFETY: a handle of our own to it, which would keep it alive
        unsafe { CloseHandle(mutex) };
    }
    (!there && !mutex.is_null()).then_some(mutex)
}

/// Whether the process that has the name took `own`.
fn hand_over(names: &Names, own: &Start) -> bool {
    let mut window: HWND = null_mut();
    // the mutex is there a moment before the window is
    for _ in 0..40 {
        // SAFETY: both names end with a NUL and outlive the call
        window = unsafe { FindWindowW(names.class.as_ptr(), names.window.as_ptr()) };
        if !window.is_null() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    if window.is_null() {
        return false;
    }
    let mut sent = own.folder.to_string_lossy().into_owned();
    for arg in &own.args {
        sent.push('\0');
        sent.push_str(arg);
    }
    let Ok(length) = u32::try_from(sent.len()) else {
        return false;
    };
    let data = COPYDATASTRUCT {
        dwData: SENT,
        cbData: length,
        lpData: sent.as_ptr().cast_mut().cast(),
    };
    // SAFETY: the window may be gone by now, which the calls answer. The data
    // outlives the call, which returns once it was taken or the time is up
    unsafe {
        // Windows lets this start come forward, not the process that runs: it
        // gets that right
        let mut process = 0;
        GetWindowThreadProcessId(window, &raw mut process);
        if process != 0 {
            AllowSetForegroundWindow(process);
        }
        let mut taken = 0;
        let sent = SendMessageTimeoutW(
            window,
            WM_COPYDATA,
            0,
            &raw const data as LPARAM,
            SMTO_NORMAL,
            ANSWER_MS,
            &raw mut taken,
        );
        sent != 0 && taken == 1
    }
}

/// Makes the window that hears later starts, on a thread that only does that.
fn listen(names: Names, heard: Heard) -> Option<(HWND, JoinHandle<()>)> {
    let (tell, told) = mpsc::channel::<usize>();
    let thread = std::thread::Builder::new()
        .name("starts".to_owned())
        .spawn(move || {
            // SAFETY: the names and `heard` outlive the window, which this
            // thread makes, serves and sees go before it returns
            unsafe {
                let module = GetModuleHandleW(null());
                let class = WNDCLASSEXW {
                    cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).unwrap_or_default(),
                    style: 0,
                    lpfnWndProc: Some(serve),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: module,
                    hIcon: null_mut(),
                    hCursor: null_mut(),
                    hbrBackground: null_mut(),
                    lpszMenuName: null(),
                    lpszClassName: names.class.as_ptr(),
                    hIconSm: null_mut(),
                };
                RegisterClassExW(&raw const class);
                // a tool window is never in the taskbar
                let window = CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    names.class.as_ptr(),
                    names.window.as_ptr(),
                    WS_OVERLAPPED,
                    0,
                    0,
                    0,
                    0,
                    null_mut(),
                    null_mut(),
                    module,
                    (&raw const heard).cast(),
                );
                let _ = tell.send(window as usize);
                if window.is_null() {
                    return;
                }
                let mut message: MSG = std::mem::zeroed();
                while GetMessageW(&raw mut message, null_mut(), 0, 0) > 0 {
                    DispatchMessageW(&raw const message);
                }
                UnregisterClassW(names.class.as_ptr(), module);
            }
        })
        .ok()?;
    let window = told.recv().ok()? as HWND;
    (!window.is_null()).then_some((window, thread))
}

/// What another start sent.
fn read(kind: usize, bytes: &[u8]) -> Option<Start> {
    let (between, bytes) = match kind {
        SENT => ('\0', bytes),
        SENT_BEFORE => ('|', bytes.split(|byte| *byte == 0).next()?),
        _ => return None,
    };
    let text = String::from_utf8_lossy(bytes);
    let mut parts = text.split(between);
    Some(Start {
        folder: PathBuf::from(parts.next()?),
        args: parts.map(str::to_owned).collect(),
    })
}

unsafe extern "system" fn serve(
    window: HWND,
    message: u32,
    first: WPARAM,
    second: LPARAM,
) -> LRESULT {
    // SAFETY: Windows gives what each message promises. The window's own
    // number is the `Heard` that `listen` keeps until the window is gone
    unsafe {
        match message {
            WM_NCCREATE => {
                let made = &*(second as *const CREATESTRUCTW);
                SetWindowLongPtrW(window, GWLP_USERDATA, made.lpCreateParams as isize);
                DefWindowProcW(window, message, first, second)
            }
            WM_COPYDATA => {
                let data = &*(second as *const COPYDATASTRUCT);
                let bytes = if data.lpData.is_null() {
                    &[]
                } else {
                    std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize)
                };
                let heard = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Heard;
                if let (Some(start), Some(heard)) = (read(data.dwData, bytes), heard.as_ref()) {
                    heard(start);
                }
                1
            }
            GO => {
                DestroyWindow(window);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(window, message, first, second),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_older_versions_sent_is_read_too() {
        let start = read(SENT_BEFORE, b"C:\\notes|ficelle.exe|a.md\0rest").unwrap();
        assert_eq!(start.folder, PathBuf::from("C:\\notes"));
        assert_eq!(start.args, ["ficelle.exe", "a.md"]);
        assert_eq!(read(7, b"x"), None);
    }
}
