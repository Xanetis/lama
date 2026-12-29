// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Files and links dropped onto the windows. winit's own drop target knows
//! files only; browsers hand over links as text. This one takes its place.

use std::ffi::{OsString, c_void};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{E_NOINTERFACE, E_POINTER, POINTL, S_OK};
use windows_sys::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, STGMEDIUM, TYMED_HGLOBAL};
use windows_sys::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Ole::{
    CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE,
    RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
};
use windows_sys::Win32::UI::Shell::DragQueryFileW;
use windows_sys::core::{GUID, HRESULT, w};

use crate::playlist;
use crate::win32::WindowHandle;

/// Called on the window's thread, from within Windows' message handling: it
/// must not wait for anything.
type OnDrop = Box<dyn Fn(Vec<PathBuf>)>;

const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
const IID_IDROPTARGET: GUID = GUID::from_u128(0x00000122_0000_0000_c000_000000000046);

/// COM's `IDropTarget`, laid out by hand: windows-sys has no interfaces.
#[repr(C)]
struct Target {
    vtable: &'static Vtable,
    references: AtomicU32,
    /// What the drag over the window now may do.
    effect: AtomicU32,
    on_drop: OnDrop,
}

#[repr(C)]
struct Vtable {
    query_interface:
        unsafe extern "system" fn(*mut Target, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut Target) -> u32,
    release: unsafe extern "system" fn(*mut Target) -> u32,
    drag_enter:
        unsafe extern "system" fn(*mut Target, *mut Data, u32, POINTL, *mut DROPEFFECT) -> HRESULT,
    drag_over: unsafe extern "system" fn(*mut Target, u32, POINTL, *mut DROPEFFECT) -> HRESULT,
    drag_leave: unsafe extern "system" fn(*mut Target) -> HRESULT,
    drop:
        unsafe extern "system" fn(*mut Target, *mut Data, u32, POINTL, *mut DROPEFFECT) -> HRESULT,
}

static VTABLE: Vtable = Vtable {
    query_interface,
    add_ref,
    release,
    drag_enter,
    drag_over,
    drag_leave,
    drop: drop_here,
};

/// The beginning of `IDataObject`, as far as it is used.
#[repr(C)]
struct Data {
    vtable: *const DataVtable,
}

#[repr(C)]
struct DataVtable {
    query_interface: usize,
    add_ref: usize,
    release: usize,
    get_data: unsafe extern "system" fn(*mut Data, *const FORMATETC, *mut STGMEDIUM) -> HRESULT,
}

/// From now on `window` takes files and links and tells `on_drop`. Has to be
/// called on the window's thread. The window lets go of it when it is
/// destroyed (winit revokes whatever is registered).
pub fn install(window: WindowHandle, on_drop: impl Fn(Vec<PathBuf>) + 'static) -> bool {
    let target = Box::into_raw(Box::new(Target {
        vtable: &VTABLE,
        references: AtomicU32::new(1),
        effect: AtomicU32::new(DROPEFFECT_NONE),
        on_drop: Box::new(on_drop),
    }));
    // SAFETY: a window of this thread, on which winit has initialized OLE;
    // `target` is a valid COM object. Windows takes its own reference.
    unsafe {
        let hwnd = window.hwnd();
        RevokeDragDrop(hwnd);
        let registered = RegisterDragDrop(hwnd, target.cast()) == S_OK;
        release(target);
        registered
    }
}

unsafe extern "system" fn query_interface(
    this: *mut Target,
    id: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if out.is_null() || id.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked above; the caller follows the rules of COM.
    unsafe {
        let same = |a: &GUID| {
            let b = &*id;
            (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
        };
        if same(&IID_IUNKNOWN) || same(&IID_IDROPTARGET) {
            add_ref(this);
            *out = this.cast();
            S_OK
        } else {
            *out = std::ptr::null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn add_ref(this: *mut Target) -> u32 {
    // SAFETY: alive as long as there are references.
    unsafe { (*this).references.fetch_add(1, Ordering::Relaxed) + 1 }
}

unsafe extern "system" fn release(this: *mut Target) -> u32 {
    // SAFETY: made by `Box::into_raw`; nobody uses it after the last release.
    unsafe {
        let left = (*this).references.fetch_sub(1, Ordering::AcqRel) - 1;
        if left == 0 {
            drop(Box::from_raw(this));
        }
        left
    }
}

unsafe extern "system" fn drag_enter(
    this: *mut Target,
    data: *mut Data,
    _keys: u32,
    _at: POINTL,
    effect: *mut DROPEFFECT,
) -> HRESULT {
    // SAFETY: valid pointers, by the rules of COM.
    unsafe {
        let ours = match contents(data).is_empty() {
            true => DROPEFFECT_NONE,
            // Browsers may allow links to be linked only.
            false if *effect & DROPEFFECT_COPY != 0 => DROPEFFECT_COPY,
            false => *effect & DROPEFFECT_LINK,
        };
        (*this).effect.store(ours, Ordering::Relaxed);
        *effect = ours;
    }
    S_OK
}

unsafe extern "system" fn drag_over(
    this: *mut Target,
    _keys: u32,
    _at: POINTL,
    effect: *mut DROPEFFECT,
) -> HRESULT {
    // SAFETY: as above.
    unsafe { *effect = (*this).effect.load(Ordering::Relaxed) };
    S_OK
}

unsafe extern "system" fn drag_leave(_this: *mut Target) -> HRESULT {
    S_OK
}

unsafe extern "system" fn drop_here(
    this: *mut Target,
    data: *mut Data,
    _keys: u32,
    _at: POINTL,
    effect: *mut DROPEFFECT,
) -> HRESULT {
    // SAFETY: as above.
    unsafe {
        *effect = (*this).effect.load(Ordering::Relaxed);
        let what = contents(data);
        if !what.is_empty() {
            ((*this).on_drop)(what);
        }
    }
    S_OK
}

/// Files, or else network addresses.
unsafe fn contents(data: *mut Data) -> Vec<PathBuf> {
    static LINK: OnceLock<u16> = OnceLock::new();
    // SAFETY: the name is a valid string.
    let link = *LINK
        .get_or_init(|| unsafe { RegisterClipboardFormatW(w!("UniformResourceLocatorW")) as u16 });
    // SAFETY: `data` is alive during the call this is a part of.
    unsafe {
        let files = with(data, CF_HDROP, |m| {
            let drop = m.u.hGlobal;
            let count = DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0);
            let file = |i| {
                let len = DragQueryFileW(drop, i, std::ptr::null_mut(), 0);
                let mut name = vec![0u16; len as usize + 1];
                let len = DragQueryFileW(drop, i, name.as_mut_ptr(), len + 1);
                PathBuf::from(OsString::from_wide(&name[..len as usize]))
            };
            (0..count).map(file).collect::<Vec<_>>()
        });
        if let Some(files) = files.filter(|f| !f.is_empty()) {
            return files;
        }
        for format in [link, CF_UNICODETEXT] {
            let text = with(data, format, |m| {
                let memory = m.u.hGlobal;
                let start = GlobalLock(memory).cast::<u16>();
                if start.is_null() {
                    return String::new();
                }
                let text = std::slice::from_raw_parts(start, GlobalSize(memory) / 2);
                let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
                let text = String::from_utf16_lossy(&text[..end]);
                GlobalUnlock(memory);
                text
            });
            let found = playlist::addresses(&text.unwrap_or_default());
            if !found.is_empty() {
                return found;
            }
        }
    }
    Vec::new()
}

/// Hands `read` the data in one format, if it is there.
unsafe fn with<T>(data: *mut Data, format: u16, read: impl FnOnce(&STGMEDIUM) -> T) -> Option<T> {
    let wanted = FORMATETC {
        cfFormat: format,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT,
        lindex: -1,
        tymed: TYMED_HGLOBAL as u32,
    };
    // SAFETY: a valid data object; the medium is released once it was read.
    unsafe {
        let mut medium: STGMEDIUM = std::mem::zeroed();
        if ((*(*data).vtable).get_data)(data, &wanted, &mut medium) != S_OK {
            return None;
        }
        let result = (medium.tymed == TYMED_HGLOBAL as u32).then(|| read(&medium));
        ReleaseStgMedium(&mut medium);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use windows_sys::Win32::Foundation::DV_E_FORMATETC;
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc};

    /// A data object that offers one text in one format.
    #[repr(C)]
    struct Offer {
        data: Data,
        format: u16,
        text: &'static str,
    }

    unsafe extern "system" fn get_data(
        this: *mut Data,
        wanted: *const FORMATETC,
        medium: *mut STGMEDIUM,
    ) -> HRESULT {
        // SAFETY: `this` is the beginning of an `Offer`; the memory is as
        // large as the text and its new owner frees it.
        unsafe {
            let offer = &*this.cast::<Offer>();
            if (*wanted).cfFormat != offer.format {
                return DV_E_FORMATETC;
            }
            let text: Vec<u16> = offer.text.encode_utf16().chain([0]).collect();
            let memory = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2);
            let place = GlobalLock(memory).cast::<u16>();
            std::ptr::copy_nonoverlapping(text.as_ptr(), place, text.len());
            GlobalUnlock(memory);
            (*medium).tymed = TYMED_HGLOBAL as u32;
            (*medium).u.hGlobal = memory;
        }
        S_OK
    }

    #[test]
    fn links_are_taken_and_other_text_is_not() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let sink = got.clone();
        let target = Box::into_raw(Box::new(Target {
            vtable: &VTABLE,
            references: AtomicU32::new(1),
            effect: AtomicU32::new(DROPEFFECT_NONE),
            on_drop: Box::new(move |what| sink.lock().unwrap().extend(what)),
        }));
        let vtable = DataVtable {
            query_interface: 0,
            add_ref: 0,
            release: 0,
            get_data,
        };
        // SAFETY: the name is a valid string.
        let link = unsafe { RegisterClipboardFormatW(w!("UniformResourceLocatorW")) as u16 };
        let drag = |format, text, allowed: DROPEFFECT| {
            let mut offer = Offer {
                data: Data { vtable: &vtable },
                format,
                text,
            };
            let data = (&raw mut offer).cast::<Data>();
            let at = POINTL { x: 0, y: 0 };
            let mut effect = allowed;
            // SAFETY: both objects live longer than the calls.
            unsafe {
                assert_eq!(drag_enter(target, data, 0, at, &mut effect), S_OK);
                let shown = effect;
                effect = allowed;
                assert_eq!(drag_over(target, 0, at, &mut effect), S_OK);
                assert_eq!(effect, shown);
                if shown != DROPEFFECT_NONE {
                    assert_eq!(drop_here(target, data, 0, at, &mut effect), S_OK);
                }
            }
            (effect, std::mem::take(&mut *got.lock().unwrap()))
        };
        let all = DROPEFFECT_COPY | DROPEFFECT_LINK;
        let there = vec![PathBuf::from("https://a.pl/x")];
        assert_eq!(
            drag(link, "https://a.pl/x", all),
            (DROPEFFECT_COPY, there.clone())
        );
        assert_eq!(
            drag(link, "https://a.pl/x", DROPEFFECT_LINK),
            (DROPEFFECT_LINK, there.clone())
        );
        assert_eq!(
            drag(CF_UNICODETEXT, "https://a.pl/x\r\n", all),
            (DROPEFFECT_COPY, there)
        );
        assert_eq!(
            drag(CF_UNICODETEXT, "ala ma kota", all),
            (DROPEFFECT_NONE, vec![])
        );
        assert_eq!(
            drag(link, "file:///C:/a.mp3", all),
            (DROPEFFECT_NONE, vec![])
        );

        // COM's bookkeeping: asked for an interface, given back, then freed.
        let mut out = std::ptr::null_mut();
        // SAFETY: `target` has one reference left, given up at the end.
        unsafe {
            assert_eq!(query_interface(target, &IID_IDROPTARGET, &mut out), S_OK);
            assert_eq!(out, target.cast());
            let other = GUID::from_u128(1);
            assert_eq!(query_interface(target, &other, &mut out), E_NOINTERFACE);
            assert!(out.is_null());
            assert_eq!(release(target), 1);
            assert_eq!(Arc::strong_count(&got), 2);
            assert_eq!(release(target), 0);
        }
        assert_eq!(Arc::strong_count(&got), 1);
    }
}
