//! Clipboard change detection and the formats the shelf and history use.

use std::path::{Path, PathBuf};
use windows::core::w;
use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

const CF_HDROP: u32 = 15;

pub fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

pub fn global(bytes: &[u8]) -> windows::core::Result<HGLOBAL> {
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let p = GlobalLock(h) as *mut u8;
        if p.is_null() {
            return Err(windows::core::Error::from_win32());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        let _ = GlobalUnlock(h);
        Ok(h)
    }
}

/// The CF_HDROP payload: a DROPFILES header followed by a double-null list of paths.
pub fn drop_files(paths: &[PathBuf]) -> Vec<u8> {
    let mut out = Vec::new();
    for v in [20u32, 0, 0, 0, 1] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for p in paths {
        for u in p.to_string_lossy().encode_utf16().chain(Some(0)) {
            out.extend_from_slice(&u.to_le_bytes());
        }
    }
    out.extend_from_slice(&[0, 0]);
    out
}

pub fn files_from(drop: HDROP) -> Vec<PathBuf> {
    unsafe {
        let count = DragQueryFileW(drop, u32::MAX, None);
        (0..count)
            .map(|i| {
                let len = DragQueryFileW(drop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                DragQueryFileW(drop, i, Some(&mut buf));
                PathBuf::from(String::from_utf16_lossy(&buf[..len]))
            })
            .collect()
    }
}

/// True when the program that copied asked not to be recorded (password managers do).
pub fn is_private() -> bool {
    unsafe {
        let exclude = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        if IsClipboardFormatAvailable(exclude).is_ok() {
            return true;
        }
        let history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if IsClipboardFormatAvailable(history).is_err() {
            return false;
        }
        // When the flag cannot be read, treat the content as private.
        if OpenClipboard(None).is_err() {
            return true;
        }
        let mut private = true;
        if let Ok(h) = GetClipboardData(history) {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u32;
            if !p.is_null() {
                private = p.read_unaligned() == 0;
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
        private
    }
}

pub fn read_files() -> Vec<PathBuf> {
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP).is_err() || OpenClipboard(None).is_err() {
            return Vec::new();
        }
        let out = GetClipboardData(CF_HDROP).map(|h| files_from(HDROP(h.0))).unwrap_or_default();
        let _ = CloseClipboard();
        out
    }
}

pub fn write_files(paths: &[PathBuf]) -> bool {
    let Ok(h) = global(&drop_files(paths)) else { return false };
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let ok = SetClipboardData(CF_HDROP, Some(HANDLE(h.0))).is_ok();
        let _ = CloseClipboard();
        ok
    }
}

pub fn read_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok().filter(|t| !t.trim().is_empty())
}

pub fn write_text(text: &str) -> bool {
    arboard::Clipboard::new().and_then(|mut c| c.set_text(text)).is_ok()
}

/// (width, height, RGBA pixels)
pub fn read_image() -> Option<(u32, u32, Vec<u8>)> {
    let img = arboard::Clipboard::new().ok()?.get_image().ok()?;
    Some((img.width as u32, img.height as u32, img.bytes.into_owned()))
}

pub fn write_image(path: &Path) -> bool {
    let Ok(img) = image::open(path) else { return false };
    let img = img.to_rgba8();
    let (width, height) = (img.width() as usize, img.height() as usize);
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_image(arboard::ImageData { width, height, bytes: img.into_raw().into() }))
        .is_ok()
}
