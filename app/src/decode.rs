// SPDX-License-Identifier: MIT
//! Loading pictures from the disk or from a comic book, in the colours of the screen (decoding is in `lbf-imaging`).

pub use lbf_imaging::{ColorTarget, EXTENSIONS, Frame, Image, is_image};

use crate::book::Book;
use lbf_imaging::{Options, Source};
use std::path::Path;
use std::sync::Arc;

/// Everything a worker thread needs to load a picture.
#[derive(Clone)]
pub struct Loader {
    /// The open book; None: pictures are files.
    pub book: Option<Arc<Book>>,
    /// The screen's colours; None: colour management is off.
    pub color: Option<Arc<ColorTarget>>,
}

/// Enough of a page to find its size, even behind a large embedded profile or thumbnail.
const HEADER: u64 = 256 * 1024;

impl Loader {
    pub fn image(&self, p: &Path, max_w: u32, max_h: u32) -> Result<Image, String> {
        let opts = Options { max_w, max_h, color: self.color.as_deref() };
        match &self.book {
            Some(b) => lbf_imaging::decode_with(Source::Bytes(&b.read(p)?), &opts),
            None => lbf_imaging::decode_with(Source::File(p), &opts),
        }
    }

    pub fn size(&self, p: &Path) -> Option<(u32, u32)> {
        let info = match &self.book {
            Some(b) => lbf_imaging::info_of(Source::Bytes(&b.read_start(p, HEADER).ok()?)).or_else(|| lbf_imaging::info_of(Source::Bytes(&b.read(p).ok()?))),
            None => lbf_imaging::info(p),
        };
        info.map(|(w, h, _)| (w, h))
    }

    pub fn frames(&self, p: &Path, max_side: u32, max_bytes: usize) -> Vec<Frame> {
        match &self.book {
            Some(b) => b.read(p).and_then(|d| lbf_imaging::decode_frames_of(Source::Bytes(&d), max_side, max_bytes)),
            None => lbf_imaging::decode_frames(p, max_side, max_bytes),
        }
        .unwrap_or_default()
    }

    /// Loaded for the same book and screen as `other`?
    pub fn same(&self, other: &Loader) -> bool {
        let ptr = |a: &Option<Arc<ColorTarget>>| a.as_ref().map(Arc::as_ptr);
        self.book.as_ref().map(Arc::as_ptr) == other.book.as_ref().map(Arc::as_ptr) && ptr(&self.color) == ptr(&other.color)
    }
}

/// The colours of the monitor a window is on. `LBF_VIEW_PROFILE=<file.icm>` pretends it has that profile (tests).
pub fn screen_colors(monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> ColorTarget {
    use windows::Win32::Graphics::Gdi::{CreateDCW, DeleteDC, GetMonitorInfoW, MONITORINFO, MONITORINFOEXW};
    use windows::Win32::UI::ColorSystem::GetICMProfileW;
    use windows::core::{PCWSTR, PWSTR};
    if let Some(p) = std::env::var_os("LBF_VIEW_PROFILE") {
        return ColorTarget::from_file(Path::new(&p));
    }
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: MONITORINFOEXW starts with MONITORINFO and says so in cbSize; the DC is deleted; the name buffer
    // length is passed along.
    unsafe {
        if !GetMonitorInfoW(monitor, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
            return ColorTarget::srgb();
        }
        let dc = CreateDCW(PCWSTR(mi.szDevice.as_ptr()), PCWSTR(mi.szDevice.as_ptr()), None, None);
        if dc.is_invalid() {
            return ColorTarget::srgb();
        }
        let mut name = [0u16; 520];
        let mut len = name.len() as u32;
        let ok = GetICMProfileW(dc, &mut len, Some(PWSTR(name.as_mut_ptr()))).as_bool();
        let _ = DeleteDC(dc);
        if ok { ColorTarget::from_file(Path::new(&lbf_win::wide::from_wide(&name))) } else { ColorTarget::srgb() }
    }
}
