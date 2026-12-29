// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! The few Win32 calls eframe does not cover. Everything here works in
//! physical pixels; converting to egui points is up to the caller.

use std::ffi::c_void;

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, GW_OWNER, GWLP_HWNDPARENT, GetCursorPos, GetWindow, GetWindowTextW,
    SetWindowLongPtrW,
};

/// A window handle that can be stored and sent between threads.
/// Only ever dereferenced through Win32 calls, which validate it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowHandle(isize);

impl WindowHandle {
    pub(crate) fn hwnd(self) -> HWND {
        self.0 as HWND
    }
}

/// Global cursor position in physical pixels.
pub fn cursor_pos() -> Option<(i32, i32)> {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: `p` is a valid, writable POINT.
    (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
}

/// Work area (screen minus taskbar) of the monitor nearest to the given
/// point, as (left, top, right, bottom) in physical pixels.
pub fn work_area_at(x: i32, y: i32) -> Option<(i32, i32, i32, i32)> {
    // SAFETY: plain value arguments; MONITOR_DEFAULTTONEAREST never returns null.
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        rcWork: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        dwFlags: 0,
    };
    // SAFETY: `info` is a valid MONITORINFO with cbSize set.
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }
    let r = info.rcWork;
    Some((r.left, r.top, r.right, r.bottom))
}

/// Finds a top-level window of the calling thread by its exact title.
/// egui creates all its windows on the main thread, so call it from there.
pub fn find_thread_window(title: &str) -> Option<WindowHandle> {
    struct Search {
        title: Vec<u16>,
        found: Option<WindowHandle>,
    }

    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: `lparam` is the `&mut Search` passed below, alive for the
        // whole EnumThreadWindows call.
        let search = unsafe { &mut *(lparam as *mut Search) };
        let mut buf = [0u16; 256];
        // SAFETY: `buf` is writable for its full length.
        let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if len > 0 && buf[..len as usize] == search.title[..] {
            search.found = Some(WindowHandle(hwnd as isize));
            return 0; // stop
        }
        1 // continue
    }

    let mut search = Search {
        title: title.encode_utf16().collect(),
        found: None,
    };
    // SAFETY: `visit` matches WNDENUMPROC and `search` outlives the call.
    unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(visit),
            &mut search as *mut Search as *mut c_void as LPARAM,
        );
    }
    search.found
}

/// Makes `owner` the owner of `window`: Windows then keeps `window` above
/// its owner, raises them together and hides `window` while the owner is
/// minimized.
pub fn set_owner(window: WindowHandle, owner: WindowHandle) {
    // SAFETY: both handles came from EnumThreadWindows; Win32 rejects stale ones.
    unsafe {
        SetWindowLongPtrW(window.hwnd(), GWLP_HWNDPARENT, owner.0);
    }
}

/// Makes `first` paint before `window` whenever both are waiting to.
///
/// Windows hands WM_PAINT to the topmost waiting window first, and eframe
/// repaints the window under the cursor on every mouse move. Without this a
/// moving mouse over a child window keeps the player (below it) from being
/// painted for as long as the mouse moves.
pub fn paint_first(first: WindowHandle, window: WindowHandle) {
    use windows_sys::Win32::Foundation::{LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{RDW_UPDATENOW, RedrawWindow};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_PAINT;

    unsafe extern "system" fn proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        first: usize,
    ) -> LRESULT {
        // SAFETY: called by Windows with a live window; `first` is validated
        // by Win32. RDW_UPDATENOW alone paints only what is already waiting.
        // If winit is busy in a handler, it postpones the paint by itself.
        unsafe {
            if msg == WM_PAINT {
                RedrawWindow(
                    first as HWND,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    RDW_UPDATENOW,
                );
            }
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
    }

    // SAFETY: both windows belong to the calling thread. Setting the same
    // procedure and id again only updates the data; comctl32 removes the
    // subclass together with the window.
    unsafe {
        SetWindowSubclass(window.hwnd(), Some(proc), 1, first.0 as usize);
    }
}

/// Current owner of `window`, if any.
pub fn owner_of(window: WindowHandle) -> Option<WindowHandle> {
    // SAFETY: Win32 validates the handle and returns null on failure.
    let owner = unsafe { GetWindow(window.hwnd(), GW_OWNER) };
    (!owner.is_null()).then_some(WindowHandle(owner as isize))
}

/// Turns off the DWM show/hide/close animations of `window`, so it
/// appears and disappears instantly.
pub fn disable_transitions(window: WindowHandle) {
    let disabled: i32 = 1; // BOOL TRUE
    // SAFETY: `disabled` is a valid BOOL for the call's duration.
    unsafe {
        DwmSetWindowAttribute(
            window.hwnd(),
            DWMWA_TRANSITIONS_FORCEDISABLED as u32,
            &disabled as *const i32 as *const c_void,
            size_of::<i32>() as u32,
        );
    }
}

impl WindowHandle {
    /// The raw HWND, for APIs that want one (e.g. media controls).
    pub fn as_ptr(self) -> *mut c_void {
        self.0 as *mut c_void
    }
}

/// The system "browse for folder" dialog. Blocks until it is closed, so call
/// it from a thread of its own (COM is set up for that thread here). No
/// owner window: an owner on another thread would tie both threads' input
/// together.
pub fn pick_folder(title: &str) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows_sys::Win32::UI::Shell::{
        BIF_EDITBOX, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, SHBrowseForFolderW,
        SHGetPathFromIDListW,
    };

    let title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: plain Win32/COM calls with valid, NUL-terminated buffers that
    // outlive them; the item list is freed with the allocator COM gave it.
    unsafe {
        let com = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let info = BROWSEINFOW {
            lpszTitle: title.as_ptr(),
            // With a "Folder:" field, so a path such as `D:\` can be typed or pasted.
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX,
            ..Default::default()
        };
        let list = SHBrowseForFolderW(&info);
        let mut result = None;
        if !list.is_null() {
            // MAX_PATH is what this call supports.
            let mut buf = [0u16; 260];
            if SHGetPathFromIDListW(list, buf.as_mut_ptr()) != 0 {
                let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                result = Some(std::ffi::OsString::from_wide(&buf[..len]).into());
            }
            CoTaskMemFree(list as *const c_void);
        }
        if com >= 0 {
            CoUninitialize();
        }
        result
    }
}

/// Whether Ctrl and Shift are physically held right now: egui hears about
/// them only in the window that had the keyboard when they were pressed,
/// which need not be the window being clicked.
pub fn ctrl_shift() -> (bool, bool) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_SHIFT};
    // SAFETY: plain query of the keyboard state.
    let down = |vk: u16| unsafe { GetAsyncKeyState(i32::from(vk)) } < 0;
    (down(VK_CONTROL), down(VK_SHIFT))
}

/// The letter of a path like `D:\Music`; none for network (UNC) paths.
fn drive_letter(path: &std::path::Path) -> Option<u8> {
    use std::path::{Component, Prefix};
    match path.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => Some(d.to_ascii_uppercase()),
            _ => None,
        },
        _ => None,
    }
}

/// Whether Windows knows the drive `path` is on; asks no disk. Always true
/// for network paths, which have no drive letter.
pub fn drive_present(path: &std::path::Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;
    let Some(d) = drive_letter(path) else {
        return true;
    };
    // SAFETY: plain query without arguments.
    let drives = unsafe { GetLogicalDrives() };
    drives == 0 || drives & (1 << u32::from(d - b'A')) != 0
}

/// Whether `path` is on a drive people unplug: a USB stick, a memory card or
/// an external USB disk (which Windows calls "fixed").
pub fn drive_ejectable(path: &std::path::Path) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        BusTypeUsb, CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{
        IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_QUERY,
    };
    use windows_sys::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE};

    let Some(d) = drive_letter(path) else {
        return false;
    };
    let wide = |s: String| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let root = wide(format!("{}:\\", d as char));
    // SAFETY: `root` is NUL-terminated.
    match unsafe { GetDriveTypeW(root.as_ptr()) } {
        DRIVE_REMOVABLE => return true,
        DRIVE_FIXED => {}
        _ => return false,
    }
    let device = wide(format!("\\\\.\\{}:", d as char));
    // All zeroes asks for the standard device description.
    let query = STORAGE_PROPERTY_QUERY::default();
    let mut answer = STORAGE_DEVICE_DESCRIPTOR::default();
    let mut len = 0u32;
    // SAFETY: valid buffers with their real sizes. No access rights are asked
    // for, so no administrator is needed; a longer answer is cut to fit.
    unsafe {
        let handle = CreateFileW(
            device.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return false;
        }
        let ok = DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            &query as *const STORAGE_PROPERTY_QUERY as *const c_void,
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            &mut answer as *mut STORAGE_DEVICE_DESCRIPTOR as *mut c_void,
            size_of::<STORAGE_DEVICE_DESCRIPTOR>() as u32,
            &mut len,
            std::ptr::null_mut(),
        );
        CloseHandle(handle);
        ok != 0 && answer.BusType == BusTypeUsb
    }
}

/// Text in the system's 8-bit encoding (Windows-1250 on a Polish system).
pub fn decode_ansi(bytes: &[u8]) -> String {
    use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar};
    let Ok(len) = i32::try_from(bytes.len()) else {
        return String::new();
    };
    // No encoding makes more UTF-16 units than there are bytes.
    let mut wide = vec![0u16; bytes.len()];
    // SAFETY: both buffers are valid for the lengths given.
    let n = unsafe { MultiByteToWideChar(CP_ACP, 0, bytes.as_ptr(), len, wide.as_mut_ptr(), len) };
    String::from_utf16_lossy(&wide[..n.max(0) as usize])
}

/// Whether Windows itself or its regional format is in Polish.
pub fn system_is_polish() -> bool {
    use windows_sys::Win32::Globalization::{GetUserDefaultLangID, GetUserDefaultUILanguage};
    /// `LANG_POLISH`; the low ten bits of a language id are the language.
    const POLISH: u16 = 0x15;
    // SAFETY: plain queries without arguments.
    let ids = unsafe { [GetUserDefaultUILanguage(), GetUserDefaultLangID()] };
    ids.iter().any(|id| id & 0x3FF == POLISH)
}

/// Local time: year, month, day, hour, minute, second.
pub fn local_time() -> [u16; 6] {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t = SYSTEMTIME::default();
    // SAFETY: `t` is a valid, writable SYSTEMTIME.
    unsafe { GetLocalTime(&mut t) };
    [t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond]
}

/// Loads these DLLs, in the order they need each other. Returns those that
/// are missing or would not load. The good ones stay loaded.
pub fn load_dlls<'a>(names: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;
    let mut failed = Vec::new();
    for name in names {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is NUL-terminated.
        if unsafe { LoadLibraryW(wide.as_ptr()) }.is_null() {
            failed.push(name);
        }
    }
    // One that is there, but whose neighbour is not, is not to blame.
    let folder = std::env::current_exe().ok();
    let folder = folder.as_deref().and_then(std::path::Path::parent);
    let absent = |n: &&str| folder.is_some_and(|f| !f.join(n).exists());
    let missing: Vec<&str> = failed.iter().copied().filter(absent).collect();
    if missing.is_empty() { failed } else { missing }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    Error,
    /// Yes or no; no is the safe answer (Enter, Esc).
    Question,
}

/// A plain system message box. Blocks until it is closed: not for the UI
/// thread while the windows are open. Returns whether the answer was yes.
pub fn message(text: &str, kind: Message) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON2, MB_ICONERROR, MB_ICONQUESTION, MB_OK, MB_SETFOREGROUND, MB_YESNO,
        MessageBoxW,
    };
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let (text, title) = (wide(text), wide("Lama"));
    let style = match kind {
        Message::Error => MB_OK | MB_ICONERROR,
        Message::Question => MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
    };
    // SAFETY: both texts are NUL-terminated; no owner window.
    let answer = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            style | MB_SETFOREGROUND,
        )
    };
    answer == IDYES
}

/// What a file is picked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileDialog {
    Open,
    /// Asks before replacing a file.
    Save,
    /// An existing file is fine (it gets the new tracks at its end).
    Add,
}

/// What files the dialog shows.
pub struct FileKind<'a> {
    pub label: &'a str,
    /// The first extension is added to a name typed without one.
    pub extensions: &'a [&'a str],
}

/// The system file dialog. Blocks until it is closed, so call it from a
/// thread of its own; no owner window, as in `pick_folder`.
pub fn pick_file(
    kind: FileDialog,
    files: FileKind,
    title: &str,
    folder: Option<&std::path::Path>,
    name: &str,
) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY,
        OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let title = wide(title);
    // Pairs of label and pattern; one more NUL ends the list.
    let patterns: Vec<String> = files.extensions.iter().map(|e| format!("*.{e}")).collect();
    let filter = wide(&format!(
        "{} ({})\0{}\0",
        files.label,
        patterns.join(", "),
        patterns.join(";")
    ));
    let extension = wide(files.extensions[0]);
    let folder: Option<Vec<u16>> = folder.map(|f| {
        f.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    });
    // Holds the suggested name, then the chosen path (32767 is the longest).
    let mut file = vec![0u16; 32768];
    for (to, from) in file.iter_mut().zip(name.encode_utf16().take(255)) {
        *to = from;
    }
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        lpstrInitialDir: folder.as_ref().map_or(std::ptr::null(), |f| f.as_ptr()),
        lpstrTitle: title.as_ptr(),
        lpstrDefExt: extension.as_ptr(),
        Flags: OFN_EXPLORER
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR
            | OFN_PATHMUSTEXIST
            | match kind {
                FileDialog::Open => OFN_FILEMUSTEXIST,
                FileDialog::Save => OFN_OVERWRITEPROMPT,
                FileDialog::Add => 0,
            },
        ..Default::default()
    };
    // SAFETY: `dialog` and every buffer it points to outlive the call.
    let chosen = unsafe {
        let com = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let ok = match kind {
            FileDialog::Open => GetOpenFileNameW(&mut dialog),
            _ => GetSaveFileNameW(&mut dialog),
        };
        if com >= 0 {
            CoUninitialize();
        }
        ok != 0
    };
    let len = file.iter().position(|&c| c == 0)?;
    chosen.then(|| std::ffi::OsString::from_wide(&file[..len]).into())
}
