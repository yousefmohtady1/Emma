//! OLE drag and drop: receiving items onto the notch and dragging shelf items out.

use crate::app::Msg;
use crate::config::Item;
use std::mem::ManuallyDrop;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use windows::core::{implement, Ref, HRESULT};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::{SHCreateStdEnumFmtEtc, HDROP};
use windows_core::BOOL;

const HDROP_FORMAT: u16 = 15;
const TEXT_FORMAT: u16 = 13;

fn format(cf: u16) -> FORMATETC {
    FORMATETC { cfFormat: cf, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }
}

// ---------- dragging out ----------

#[implement(IDataObject)]
struct Data {
    formats: Vec<(u16, Vec<u8>)>,
}

impl Data_Impl {
    fn find(&self, f: *const FORMATETC) -> Option<&(u16, Vec<u8>)> {
        let f = unsafe { f.as_ref()? };
        if f.tymed & TYMED_HGLOBAL.0 as u32 == 0 {
            return None;
        }
        self.formats.iter().find(|(cf, _)| *cf == f.cfFormat)
    }
}

impl IDataObject_Impl for Data_Impl {
    fn GetData(&self, f: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        let (_, bytes) = self.find(f).ok_or(windows::core::Error::from(DV_E_FORMATETC))?;
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: crate::clipboard::global(bytes)? },
            pUnkForRelease: ManuallyDrop::new(None),
        })
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
        if self.find(f).is_some() { S_OK } else { DV_E_FORMATETC }
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
        E_NOTIMPL
    }
    fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn EnumFormatEtc(&self, direction: u32) -> windows::core::Result<IEnumFORMATETC> {
        if direction != DATADIR_GET.0 as u32 {
            return Err(E_NOTIMPL.into());
        }
        let list: Vec<FORMATETC> = self.formats.iter().map(|(cf, _)| format(*cf)).collect();
        unsafe { SHCreateStdEnumFmtEtc(&list) }
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<'_, IAdviseSink>) -> windows::core::Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

#[implement(IDropSource)]
struct Source;

impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & MK_LBUTTON.0 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }
    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Runs a drag until the mouse is released. Only copying is offered, so the
/// original files are never moved.
pub fn drag(files: Vec<PathBuf>, text: Option<String>) {
    let mut formats = Vec::new();
    if !files.is_empty() {
        formats.push((HDROP_FORMAT, crate::clipboard::drop_files(&files)));
    }
    if let Some(t) = text {
        formats.push((TEXT_FORMAT, t.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect()));
    }
    if formats.is_empty() {
        return;
    }
    let data: IDataObject = Data { formats }.into();
    let source: IDropSource = Source.into();
    let mut effect = DROPEFFECT_NONE;
    unsafe {
        let _ = DoDragDrop(&data, &source, DROPEFFECT_COPY, &mut effect);
    }
}

// ---------- receiving ----------

fn read(data: &IDataObject) -> Vec<Item> {
    unsafe {
        if let Ok(mut m) = data.GetData(&format(HDROP_FORMAT)) {
            let files = crate::clipboard::files_from(HDROP(m.u.hGlobal.0));
            ReleaseStgMedium(&mut m);
            return files.into_iter().map(Item::File).collect();
        }
        if let Ok(mut m) = data.GetData(&format(TEXT_FORMAT)) {
            let h = m.u.hGlobal;
            let p = GlobalLock(h) as *const u16;
            let mut out = Vec::new();
            if !p.is_null() {
                let all = std::slice::from_raw_parts(p, GlobalSize(h) / 2);
                let end = all.iter().position(|&c| c == 0).unwrap_or(all.len());
                out.push(Item::Text(String::from_utf16_lossy(&all[..end])));
                let _ = GlobalUnlock(h);
            }
            ReleaseStgMedium(&mut m);
            return out;
        }
    }
    Vec::new()
}

#[implement(IDropTarget)]
struct Target {
    tx: Sender<Msg>,
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, _: Ref<'_, IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let _ = self.tx.send(Msg::DragOver);
        unsafe { *effect = DROPEFFECT_COPY };
        Ok(())
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        unsafe { *effect = DROPEFFECT_COPY };
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn Drop(&self, data: Ref<'_, IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        if let Some(data) = data.as_ref() {
            let _ = self.tx.send(Msg::Dropped(read(data)));
        }
        unsafe { *effect = DROPEFFECT_COPY };
        Ok(())
    }
}

pub fn register(hwnd: HWND, tx: Sender<Msg>) -> bool {
    let target: IDropTarget = Target { tx }.into();
    unsafe {
        // winit registers its own target; ours replaces it.
        let _ = RevokeDragDrop(hwnd);
        RegisterDragDrop(hwnd, &target).is_ok()
    }
}
