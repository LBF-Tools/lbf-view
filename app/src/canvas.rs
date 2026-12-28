// SPDX-License-Identifier: MIT
//! Direct2D drawing: one HWND render target and a bitmap per image on screen (one, two pages in comic mode, a few
//! in webtoon mode, the current frame of an animation); high-quality cubic downscaling, nearest-neighbour when zoomed
//! in a lot.
//!
//! Smooth panning (ADR-007): a cubic downscale of a 5000-px picture costs the software renderer tens of milliseconds
//! per frame. When an image is drawn twice in a row at the same reduced scale, a copy at that scale is made once and
//! later frames are plain 1:1 copies. Animations and live zooming change image or scale every frame, so they never
//! pay for the extra copy.

use crate::decode::Image;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::Interface;

const D2DERR_RECREATE_TARGET: i32 = 0x8899_000C_u32 as i32;

pub struct Canvas {
    factory: ID2D1Factory,
    target: Option<ID2D1HwndRenderTarget>,
    /// Bitmaps by image identity (address); those not drawn in a frame are dropped.
    bitmaps: Vec<(usize, ID2D1Bitmap)>,
    /// Pre-scaled copies: (image, scale bits, bitmap).
    scaled: Vec<(usize, u32, ID2D1Bitmap)>,
    /// What the previous frame drew below 1:1: (image, scale bits).
    last: Vec<(usize, u32)>,
    /// `LBF_VIEW_DRAWLOG=<file>`: append each frame's draw time (tests and tuning).
    log: Option<std::path::PathBuf>,
    /// `LBF_VIEW_PRESCALE=0` turns the pre-scaled copies off (for comparisons).
    prescale: bool,
}

/// Drawn below this scale, an image is a candidate for a pre-scaled copy.
const PRESCALE_BELOW: f32 = 0.95;

fn pixel_format() -> D2D1_PIXEL_FORMAT {
    D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }
}

/// Where and how large the image is drawn (window pixels).
#[derive(Debug, Clone, Copy)]
pub struct View {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}

impl Canvas {
    pub fn new() -> Option<Canvas> {
        // SAFETY: factory creation has no preconditions.
        let factory = unsafe { D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()? };
        let log = std::env::var_os("LBF_VIEW_DRAWLOG").map(std::path::PathBuf::from);
        let prescale = std::env::var("LBF_VIEW_PRESCALE").map_or(true, |v| v != "0");
        Some(Canvas { factory, target: None, bitmaps: vec![], scaled: vec![], last: vec![], log, prescale })
    }

    fn ensure_target(&mut self, hwnd: HWND, w: u32, h: u32) -> Option<&ID2D1HwndRenderTarget> {
        if self.target.is_none() {
            // Software rendering: no GPU driver in the process (~37 MB less private memory);
            // fast enough for still images at screen resolution.
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: pixel_format(),
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let hprops = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd, pixelSize: D2D_SIZE_U { width: w, height: h }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
            // SAFETY: valid property structs.
            self.target = unsafe { self.factory.CreateHwndRenderTarget(&props, &hprops).ok() };
            self.bitmaps.clear();
            self.scaled.clear();
        }
        self.target.as_ref()
    }

    pub fn resize(&self, w: u32, h: u32) {
        if let Some(t) = &self.target {
            // SAFETY: plain resize.
            unsafe {
                let _ = t.Resize(&D2D_SIZE_U { width: w, height: h });
            }
        }
    }

    /// Drops all bitmaps (call when an image's pixels are replaced in place).
    pub fn invalidate_bitmap(&mut self) {
        self.bitmaps.clear();
        self.scaled.clear();
        self.last.clear();
    }

    /// Renders `bmp` once at `w`×`h` with the cubic filter into a bitmap the window target can copy 1:1.
    fn prescale(target: &ID2D1HwndRenderTarget, bmp: &ID2D1Bitmap, w: u32, h: u32) -> Option<ID2D1Bitmap> {
        // SAFETY: an off-screen target compatible with ours; drawn and finished before its bitmap is taken.
        unsafe {
            let rt = target
                .CreateCompatibleRenderTarget(
                    Some(&D2D_SIZE_F { width: w as f32, height: h as f32 }),
                    Some(&D2D_SIZE_U { width: w, height: h }),
                    Some(&pixel_format()),
                    D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
                )
                .ok()?;
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            let dest = D2D_RECT_F { left: 0.0, top: 0.0, right: w as f32, bottom: h as f32 };
            match rt.cast::<ID2D1DeviceContext>() {
                Ok(dc) => dc.DrawBitmap(bmp, Some(&dest), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None),
                Err(_) => rt.DrawBitmap(bmp, Some(&dest), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None),
            }
            rt.EndDraw(None, None).ok()?;
            rt.GetBitmap().ok()
        }
    }

    /// Draws each image at its view (window pixels, scale relative to the decoded size).
    pub fn draw(&mut self, hwnd: HWND, size: (u32, u32), bg: (f32, f32, f32), items: &[(&Image, View)]) {
        let started = std::time::Instant::now();
        let Some(target) = self.ensure_target(hwnd, size.0, size.1).cloned() else { return };
        // SAFETY: Direct2D drawing on our render target; bitmap data outlives CreateBitmap.
        unsafe {
            let mut used: Vec<(usize, ID2D1Bitmap)> = Vec::with_capacity(items.len());
            for (img, _) in items {
                let key = *img as *const Image as usize;
                if used.iter().any(|(k, _)| *k == key) {
                    continue;
                }
                let bmp = match self.bitmaps.iter().position(|(k, _)| *k == key) {
                    Some(i) => Some(self.bitmaps.swap_remove(i).1),
                    None => {
                        let props = D2D1_BITMAP_PROPERTIES { pixelFormat: pixel_format(), dpiX: 96.0, dpiY: 96.0 };
                        target
                            .CreateBitmap(D2D_SIZE_U { width: img.width, height: img.height }, Some(img.pixels.as_ptr() as *const _), img.width * 4, &props)
                            .ok()
                    }
                };
                if let Some(b) = bmp {
                    used.push((key, b));
                }
            }
            self.bitmaps = used;
            // Pre-scaled copies: keep the ones still on screen at the same scale, make new ones for images that
            // stood still at a reduced scale for two frames.
            let mut drawn_small = Vec::new();
            let mut keep: Vec<(usize, u32, ID2D1Bitmap)> = Vec::new();
            for (img, view) in items {
                let key = *img as *const Image as usize;
                if !self.prescale || view.scale >= PRESCALE_BELOW {
                    continue;
                }
                let bits = view.scale.to_bits();
                drawn_small.push((key, bits));
                if keep.iter().any(|(k, b, _)| *k == key && *b == bits) {
                    continue;
                }
                if let Some(i) = self.scaled.iter().position(|(k, b, _)| *k == key && *b == bits) {
                    keep.push(self.scaled.swap_remove(i));
                } else if self.last.contains(&(key, bits))
                    && let Some((_, bmp)) = self.bitmaps.iter().find(|(k, _)| *k == key)
                {
                    let (w, h) = (((img.width as f32 * view.scale).round() as u32).max(1), ((img.height as f32 * view.scale).round() as u32).max(1));
                    if let Some(s) = Self::prescale(&target, bmp, w, h) {
                        keep.push((key, bits, s));
                    }
                }
            }
            self.scaled = keep;
            self.last = drawn_small;
            target.BeginDraw();
            target.Clear(Some(&D2D1_COLOR_F { r: bg.0, g: bg.1, b: bg.2, a: 1.0 }));
            for (img, view) in items {
                let key = *img as *const Image as usize;
                let view = *view;
                if let Some((_, _, s)) = self.scaled.iter().find(|(k, b, _)| *k == key && *b == view.scale.to_bits()) {
                    // Whole-pixel position: a 1:1 copy, no resampling.
                    let sz = s.GetPixelSize();
                    let (x, y) = (view.x.round(), view.y.round());
                    let dest = D2D_RECT_F { left: x, top: y, right: x + sz.width as f32, bottom: y + sz.height as f32 };
                    target.DrawBitmap(s, Some(&dest), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
                    continue;
                }
                let Some((_, bmp)) = self.bitmaps.iter().find(|(k, _)| *k == key) else { continue };
                let dest =
                    D2D_RECT_F { left: view.x, top: view.y, right: view.x + img.width as f32 * view.scale, bottom: view.y + img.height as f32 * view.scale };
                match target.cast::<ID2D1DeviceContext>() {
                    Ok(dc) => {
                        let mode = if view.scale >= 3.0 { D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR } else { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC };
                        dc.DrawBitmap(bmp, Some(&dest), 1.0, mode, None, None);
                    }
                    Err(_) => target.DrawBitmap(bmp, Some(&dest), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None),
                }
            }
            if let Err(e) = target.EndDraw(None, None)
                && e.code().0 == D2DERR_RECREATE_TARGET
            {
                self.target = None;
                self.bitmaps.clear();
                self.scaled.clear();
            }
        }
        if let Some(p) = &self.log {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
                let _ = writeln!(f, "{:.2}", started.elapsed().as_secs_f64() * 1000.0);
            }
        }
    }
}
