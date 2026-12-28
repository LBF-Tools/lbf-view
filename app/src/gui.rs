// SPDX-License-Identifier: MIT
//! The LBF View window: navigation, zoom/pan, full screen, prefetching; animated GIFs; comic mode (two pages, either
//! reading direction) and webtoon mode (the folder as one vertical strip).

use crate::TOOL;
use crate::canvas::{Canvas, View};
use crate::decode::{self, EXTENSIONS, Frame, Image};
use crate::folder::Folder;
use lbf_core::{AppPaths, settings as cfg};
use lbf_i18n::{Arg, num, tr, tr_args};
use lbf_ui::dialogs;
use lbf_ui::layout::Rect;
use lbf_ui::theme::TextColor;
use lbf_ui::window::{self, Placement, WindowSpec};
use lbf_ui::{Ctl, Handler, Win};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{ScreenToClient, ValidateRect};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL};
use windows::Win32::UI::WindowsAndMessaging::*;

const MSG_DECODED: u32 = lbf_ui::WM_TOOL + 1;
const ID_EMPTY: u16 = 100;
const ID_MAKE_DEFAULT: u16 = 101;
const CMD_OPEN: u16 = 200;
const CMD_COMIC: u16 = 201;
const CMD_WEBTOON: u16 = 202;
const CMD_RTL: u16 = 203;
const CMD_PLAY: u16 = 204;
const CMD_FULL: u16 = 205;
const CMD_COPY: u16 = 206;
const CMD_DELETE: u16 = 207;
const CMD_DEFAULT_APP: u16 = 208;
const CMD_UNREGISTER: u16 = 209;
const CMD_ABOUT: u16 = 210;

/// Default-app registration (plan §9.3).
const PROGID: &str = "LBF.View.Image";
const REG_NAME: &str = "LBF View";

/// Runs `f` with LBF View's registration description (this exe, localized names, every image type it opens).
fn with_registration<R>(f: impl FnOnce(&lbf_shell::defaults::App) -> R) -> Option<R> {
    let exe = std::env::current_exe().ok()?;
    let (description, type_name) = (tr("app-description"), tr("file-type-image"));
    let dotted: Vec<String> = EXTENSIONS.iter().map(|e| format!(".{e}")).collect();
    let exts: Vec<&str> = dotted.iter().map(String::as_str).collect();
    Some(f(&lbf_shell::defaults::App {
        name: REG_NAME,
        key: r"LBF Tools\LBF View",
        description: &description,
        exe: &exe,
        progid: PROGID,
        type_name: &type_name,
        extensions: &exts,
    }))
}

fn is_registered() -> bool {
    with_registration(|a| lbf_shell::defaults::is_registered(lbf_shell::defaults::SOFTWARE, a)).unwrap_or(false)
}
const MAX_CACHE: usize = 3;
const MSG_FRAMES: u32 = lbf_ui::WM_TOOL + 2;
const MSG_SIZES: u32 = lbf_ui::WM_TOOL + 3;
const MSG_STRIP: u32 = lbf_ui::WM_TOOL + 4;
const TIMER_ANIM: usize = 1;
/// Pixels an animation may hold in memory (frames beyond it are not played).
const MAX_ANIM_BYTES: usize = 192 * 1024 * 1024;
/// Widest a webtoon strip is shown (wider windows get margins).
const STRIP_MAX_W: f32 = 1100.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Mode {
    #[default]
    Single,
    /// Two pages side by side.
    Comic,
    /// The whole folder as one continuous vertical strip.
    Webtoon,
}

struct Anim {
    path: PathBuf,
    frames: Arc<Vec<Frame>>,
    at: usize,
    playing: bool,
}

#[derive(Default)]
struct Strip {
    /// Pixel size of every file (None until read).
    sizes: Vec<Option<(u32, u32)>>,
    scroll: f32,
    images: Vec<(usize, Arc<Image>)>,
    requested: Vec<usize>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
struct WindowPos {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    maximized: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    window: Option<WindowPos>,
    mode: Mode,
    /// Comic pages read right to left (manga, Persian comics).
    comic_rtl: bool,
}

struct Decoded {
    path: PathBuf,
    result: Result<Arc<Image>, String>,
}

struct App {
    paths: AppPaths,
    settings: Settings,
    initial: Option<PathBuf>,
    folder: Folder,
    current: Option<(PathBuf, Arc<Image>)>,
    cache: Vec<(PathBuf, Arc<Image>)>,
    requested: Vec<PathBuf>,
    worker: Option<Sender<PathBuf>>,
    canvas: Option<Canvas>,
    view: View,
    fit: bool,
    drag: Option<(i32, i32, f32, f32)>,
    empty: Option<Ctl>,
    /// "Make LBF View your photo viewer…" on the empty screen (until it is the viewer, or in portable mode).
    make_default: Option<Ctl>,
    /// Saved style/placement while in full screen.
    fullscreen: Option<(isize, WINDOWPLACEMENT)>,
    mode: Mode,
    anim: Option<Anim>,
    strip: Strip,
    dpi: u32,
}

pub fn run(paths: AppPaths, initial: Option<PathBuf>) {
    let settings: Settings = cfg::load(&paths.settings_file());
    let saved = settings.window;
    let app = App {
        paths,
        settings,
        initial,
        folder: Folder::default(),
        current: None,
        cache: vec![],
        requested: vec![],
        worker: None,
        canvas: None,
        view: View { x: 0.0, y: 0.0, scale: 1.0 },
        fit: true,
        drag: None,
        empty: None,
        make_default: None,
        fullscreen: None,
        mode: Mode::Single,
        anim: None,
        strip: Strip::default(),
        dpi: 96,
    };
    let spec = WindowSpec {
        class: "LBF.View.Main".into(),
        title: tr("app-title"),
        width: 1000,
        height: 700,
        min_width: 320,
        min_height: 240,
        accept_files: true,
        main: true,
        popup: false,
    };
    if let Ok(w) = window::create(spec, Box::new(app)) {
        if let Some(p) = saved {
            w.restore_placement(Placement { x: p.x, y: p.y, w: p.w, h: p.h, maximized: p.maximized });
        }
        window::show(w);
        lbf_ui::run();
    }
}

fn lparam_xy(l: LPARAM) -> (i32, i32) {
    ((l.0 & 0xFFFF) as i16 as i32, ((l.0 >> 16) & 0xFFFF) as i16 as i32)
}

impl App {
    fn start_worker(&mut self, w: Win) {
        let (tx, rx) = channel::<PathBuf>();
        let ui = w.handle();
        // Cap decoded size at twice the largest screen side (memory-bounded; enough for 2× zoom).
        let area = window::work_area_at(0, 0);
        let max_side = ((area.w.max(area.h) * 2) as u32).clamp(4096, 8192);
        std::thread::spawn(move || {
            let _com = lbf_win::com::ComGuard::mta();
            for path in rx {
                let result = decode::decode(&path, max_side).map(Arc::new);
                ui.post(MSG_DECODED, Decoded { path, result });
            }
        });
        self.worker = Some(tx);
    }

    fn request(&mut self, p: &Path) {
        if self.cache.iter().any(|(c, _)| c == p) || self.requested.iter().any(|r| r == p) {
            return;
        }
        self.requested.push(p.to_path_buf());
        if let Some(tx) = &self.worker {
            let _ = tx.send(p.to_path_buf());
        }
    }

    fn open(&mut self, w: Win, file: &Path) {
        self.folder = Folder::open(file);
        self.show_current(w);
    }

    fn show_current(&mut self, w: Win) {
        let Some(p) = self.folder.current().cloned() else { return };
        if self.anim.as_ref().is_some_and(|a| a.path != p) {
            self.anim = None;
            w.kill_timer(TIMER_ANIM);
            if let Some(c) = &mut self.canvas {
                c.invalidate_bitmap();
            }
        }
        if self.mode == Mode::Webtoon {
            self.update_title(w);
            w.invalidate();
            return;
        }
        if let Some((_, img)) = self.cache.iter().find(|(c, _)| *c == p) {
            self.current = Some((p.clone(), Arc::clone(img)));
            if let Some(c) = &mut self.canvas {
                c.invalidate_bitmap();
            }
            self.fit = true;
            self.apply_fit(w);
            self.set_empty(None);
            self.load_animation(w, &p);
        } else {
            self.set_empty(Some(tr("loading")));
            self.request(&p);
        }
        for n in self.folder.neighbours() {
            self.request(&n);
        }
        // Comic mode shows the next page too.
        if self.mode == Mode::Comic
            && let Some(next) = self.folder.files.get(self.folder.index + 1).cloned()
        {
            self.request(&next);
        }
        self.update_title(w);
        w.invalidate();
    }

    // ---- animation ---------------------------------------------------------------------

    /// Animated GIF, PNG (APNG) and WebP play; the first frame shows while the rest are composed.
    fn load_animation(&mut self, w: Win, p: &Path) {
        if !p.extension().and_then(|e| e.to_str()).is_some_and(|e| ["gif", "png", "apng", "webp"].iter().any(|x| x.eq_ignore_ascii_case(e)))
            || self.anim.as_ref().is_some_and(|a| a.path == p)
        {
            return;
        }
        let (h, path) = (w.handle(), p.to_path_buf());
        std::thread::spawn(move || {
            let _com = lbf_win::com::ComGuard::mta();
            let frames = decode::decode_frames(&path, 8192, MAX_ANIM_BYTES).unwrap_or_default();
            h.post(MSG_FRAMES, (path, frames));
        });
    }

    fn on_frames(&mut self, w: Win, path: PathBuf, frames: Vec<Frame>) {
        if frames.len() < 2 || self.folder.current() != Some(&path) || self.mode == Mode::Webtoon {
            return;
        }
        let first = frames[0].delay_ms;
        self.anim = Some(Anim { path, frames: Arc::new(frames), at: 0, playing: true });
        w.set_timer(TIMER_ANIM, first.max(20));
        w.invalidate();
    }

    fn anim_step(&mut self, w: Win, delta: isize) {
        let Some(a) = &mut self.anim else { return };
        let n = a.frames.len() as isize;
        a.at = ((a.at as isize + delta).rem_euclid(n)) as usize;
        let next = a.frames[a.at].delay_ms;
        if a.playing {
            w.set_timer(TIMER_ANIM, next.max(20));
        }
        w.invalidate();
    }

    fn toggle_play(&mut self, w: Win) {
        let Some(a) = &mut self.anim else { return };
        a.playing = !a.playing;
        if a.playing {
            let d = a.frames[a.at].delay_ms;
            w.set_timer(TIMER_ANIM, d.max(20));
        } else {
            w.kill_timer(TIMER_ANIM);
        }
        self.update_title(w);
    }

    // ---- modes -----------------------------------------------------------------------

    fn set_mode(&mut self, w: Win, mode: Mode) {
        let mode = if self.mode == mode { Mode::Single } else { mode };
        self.mode = mode;
        self.settings.mode = mode;
        self.anim = None;
        w.kill_timer(TIMER_ANIM);
        if let Some(c) = &mut self.canvas {
            c.invalidate_bitmap();
        }
        self.strip = Strip::default();
        if mode == Mode::Webtoon {
            self.start_strip(w);
        }
        self.fit = true;
        self.show_current(w);
        self.apply_fit(w);
        w.invalidate();
    }

    /// The two pages of comic mode with their views (reading order applied).
    fn comic_items(&self, cw: f32, ch: f32) -> Vec<(Arc<Image>, View)> {
        let find = |p: &PathBuf| self.cache.iter().find(|(c, _)| c == p).map(|(_, i)| Arc::clone(i));
        let Some(a) = self.folder.current().and_then(find) else { return vec![] };
        let b = self.folder.files.get(self.folder.index + 1).and_then(find);
        let fit_h = |i: &Image| (ch / i.height as f32).min(i.orig_width as f32 / i.width.max(1) as f32);
        let (mut sa, mut sb) = (fit_h(&a), b.as_ref().map(|i| fit_h(i)).unwrap_or(0.0));
        let total = a.width as f32 * sa + b.as_ref().map(|i| i.width as f32 * sb).unwrap_or(0.0);
        if total > cw {
            let f = cw / total;
            sa *= f;
            sb *= f;
        }
        let (wa, wb) = (a.width as f32 * sa, b.as_ref().map(|i| i.width as f32 * sb).unwrap_or(0.0));
        let x0 = (cw - wa - wb) / 2.0;
        let rtl = self.settings.comic_rtl;
        let ya = (ch - a.height as f32 * sa) / 2.0;
        let mut v = vec![(Arc::clone(&a), View { x: if rtl { x0 + wb } else { x0 }, y: ya, scale: sa })];
        if let Some(b) = b {
            let yb = (ch - b.height as f32 * sb) / 2.0;
            v.push((b, View { x: if rtl { x0 } else { x0 + wa }, y: yb, scale: sb }));
        }
        v
    }

    // ---- webtoon strip ------------------------------------------------------------------

    fn start_strip(&mut self, w: Win) {
        let files = self.folder.files.clone();
        self.strip.sizes = vec![None; files.len()];
        let h = w.handle();
        std::thread::spawn(move || {
            let _com = lbf_win::com::ComGuard::mta();
            let sizes: Vec<Option<(u32, u32)>> = files.iter().map(|p| decode::info(p).map(|(w, h, _)| (w, h))).collect();
            h.post(MSG_SIZES, sizes);
        });
    }

    fn strip_width(&self, cw: f32) -> f32 {
        cw.min(STRIP_MAX_W * (self.dpi as f32 / 96.0))
    }

    /// Top and height of every entry in the strip (unknown sizes take a placeholder height).
    fn strip_layout(&self, cw: f32) -> Vec<(f32, f32)> {
        let tw = self.strip_width(cw);
        let mut y = 0.0;
        self.strip
            .sizes
            .iter()
            .map(|s| {
                let h = match s {
                    Some((w, h)) if *w > 0 => *h as f32 * tw / *w as f32,
                    _ => tw * 1.4,
                };
                let r = (y, h);
                y += h;
                r
            })
            .collect()
    }

    /// Requests the pictures around the viewport, drops far ones, and follows the current index.
    fn strip_update(&mut self, w: Win) {
        let (cw, ch) = Self::client_size(w);
        let lay = self.strip_layout(cw);
        let total = lay.last().map(|(y, h)| y + h).unwrap_or(0.0);
        self.strip.scroll = self.strip.scroll.clamp(0.0, (total - ch).max(0.0));
        let (top, bottom) = (self.strip.scroll - ch, self.strip.scroll + ch * 2.0);
        let wanted: Vec<usize> = lay.iter().enumerate().filter(|(_, (y, h))| y + h >= top && *y <= bottom).map(|(i, _)| i).collect();
        let before = self.strip.images.len();
        self.strip.images.retain(|(i, _)| wanted.contains(i));
        if self.strip.images.len() != before
            && let Some(c) = &mut self.canvas
        {
            c.invalidate_bitmap();
        }
        let tw = self.strip_width(cw) as u32;
        for i in wanted {
            if self.strip.images.iter().any(|(k, _)| *k == i) || self.strip.requested.contains(&i) {
                continue;
            }
            let Some(p) = self.folder.files.get(i).cloned() else { continue };
            self.strip.requested.push(i);
            let h = w.handle();
            std::thread::spawn(move || {
                let _com = lbf_win::com::ComGuard::mta();
                // Full strip width, as tall as Direct2D allows.
                let img = decode::decode_box(&p, tw.max(64), 16384).ok().map(Arc::new);
                h.post(MSG_STRIP, (i, img));
            });
        }
        // The current picture is the one in the middle of the window.
        let mid = self.strip.scroll + ch / 2.0;
        if let Some(i) = lay.iter().position(|(y, h)| mid >= *y && mid < y + h)
            && i != self.folder.index
        {
            self.folder.index = i;
            self.update_title(w);
        }
        w.invalidate();
    }

    fn strip_scroll(&mut self, w: Win, dy: f32) {
        self.strip.scroll += dy;
        self.strip_update(w);
    }

    fn strip_items(&self, cw: f32) -> Vec<(Arc<Image>, View)> {
        let lay = self.strip_layout(cw);
        let tw = self.strip_width(cw);
        let x = (cw - tw) / 2.0;
        self.strip
            .images
            .iter()
            .filter_map(|(i, img)| {
                let (y, h) = *lay.get(*i)?;
                // Decoded pictures fill the strip width (a capped tall one is stretched back to its slot).
                let scale = (tw / img.width.max(1) as f32).min(h / img.height.max(1) as f32);
                Some((Arc::clone(img), View { x: x + (tw - img.width as f32 * scale) / 2.0, y: y - self.strip.scroll, scale }))
            })
            .collect()
    }

    fn on_decoded(&mut self, w: Win, d: Decoded) {
        self.requested.retain(|r| *r != d.path);
        match d.result {
            Ok(img) => {
                self.cache.push((d.path.clone(), img));
                // Keep only the current image and its neighbours.
                let mut keep: Vec<PathBuf> = self.folder.neighbours();
                if let Some(c) = self.folder.current() {
                    keep.push(c.clone());
                }
                self.cache.retain(|(p, _)| keep.contains(p));
                while self.cache.len() > MAX_CACHE {
                    self.cache.remove(0);
                }
                if self.folder.current() == Some(&d.path) && self.current.as_ref().is_none_or(|(p, _)| *p != d.path) {
                    self.show_current(w);
                }
            }
            Err(msg) => {
                if self.folder.current() == Some(&d.path) {
                    let file = d.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.current = None;
                    self.set_empty(Some(tr_args("error-open", &[("file", Arg::from(file)), ("msg", Arg::from(msg))])));
                    w.invalidate();
                }
            }
        }
    }

    fn set_empty(&self, text: Option<String>) {
        if let Some(b) = &self.make_default {
            b.show(text.is_some());
        }
        if let Some(e) = &self.empty {
            match text {
                Some(t) => {
                    e.set_text(&t);
                    e.show(true);
                }
                None => e.show(false),
            }
        }
    }

    fn update_title(&self, w: Win) {
        let Some((p, img)) = &self.current else {
            w.set_title(&tr("app-title"));
            return;
        };
        let file = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let t = tr_args(
            "title",
            &[
                ("file", Arg::from(lbf_i18n::ltr(&file))),
                ("w", Arg::Str(num(img.orig_width))),
                ("h", Arg::Str(num(img.orig_height))),
                ("index", Arg::Str(num(self.folder.index + 1))),
                ("count", Arg::Str(num(self.folder.files.len()))),
                ("zoom", Arg::Str(num((self.view.scale * 100.0 * img.width as f32 / img.orig_width.max(1) as f32).round() as u32))),
            ],
        );
        w.set_title(&format!("{t} — {}", TOOL.name));
    }

    fn client_size(w: Win) -> (f32, f32) {
        let r = w.client_rect();
        (r.w as f32, r.h as f32)
    }

    fn apply_fit(&mut self, w: Win) {
        if self.mode != Mode::Single {
            return;
        }
        let Some((_, img)) = &self.current else { return };
        let (cw, ch) = Self::client_size(w);
        // Fit to window; never upscale small images. Scale is relative to the decoded size.
        let up = img.orig_width as f32 / img.width.max(1) as f32;
        let s = (cw / img.width as f32).min(ch / img.height as f32).min(up);
        self.view = View { x: (cw - img.width as f32 * s) / 2.0, y: (ch - img.height as f32 * s) / 2.0, scale: s };
    }

    fn zoom_at(&mut self, w: Win, factor: f32, mx: f32, my: f32) {
        let Some((_, img)) = &self.current else { return };
        let real = img.orig_width as f32 / img.width.max(1) as f32; // decoded → original
        let ns = (self.view.scale * factor).clamp(0.02, 32.0 * real);
        let k = ns / self.view.scale;
        self.view = View { x: mx - (mx - self.view.x) * k, y: my - (my - self.view.y) * k, scale: ns };
        self.fit = false;
        self.update_title(w);
        w.invalidate();
    }

    fn actual_size(&mut self, w: Win, mx: f32, my: f32) {
        let Some((_, img)) = &self.current else { return };
        let target = img.orig_width as f32 / img.width.max(1) as f32;
        let f = target / self.view.scale;
        self.zoom_at(w, f, mx, my);
    }

    fn toggle_fullscreen(&mut self, w: Win) {
        // SAFETY: style and placement changes on our own window.
        unsafe {
            match self.fullscreen.take() {
                Some((style, placement)) => {
                    SetWindowLongPtrW(w.hwnd, GWL_STYLE, style);
                    let _ = SetWindowPlacement(w.hwnd, &placement);
                    let _ = SetWindowPos(w.hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
                }
                None => {
                    let style = GetWindowLongPtrW(w.hwnd, GWL_STYLE);
                    let mut placement = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                    let _ = GetWindowPlacement(w.hwnd, &mut placement);
                    let mut rc = windows::Win32::Foundation::RECT::default();
                    let _ = GetWindowRect(w.hwnd, &mut rc);
                    let mon = window::monitor_rect_at((rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2);
                    SetWindowLongPtrW(w.hwnd, GWL_STYLE, (style & !(WS_OVERLAPPEDWINDOW.0 as isize)) | WS_POPUP.0 as isize);
                    let _ = SetWindowPos(w.hwnd, Some(HWND_TOP), mon.x, mon.y, mon.w, mon.h, SWP_FRAMECHANGED);
                    self.fullscreen = Some((style, placement));
                }
            }
        }
    }

    fn delete_current(&mut self, w: Win) {
        let Some(p) = self.folder.current().cloned() else { return };
        if lbf_win::fileinfo::recycle(Some(w.hwnd), &p) {
            self.cache.retain(|(c, _)| *c != p);
            self.current = None;
            if let Some(c) = &mut self.canvas {
                c.invalidate_bitmap();
            }
            self.folder.remove_current();
            if self.folder.files.is_empty() {
                self.set_empty(Some(tr("empty")));
                self.update_title(w);
                w.invalidate();
            } else {
                self.show_current(w);
            }
        }
    }

    fn navigate(&mut self, w: Win, delta: isize) {
        if self.mode == Mode::Webtoon {
            // Jump to the start of the previous/next picture.
            let (cw, _) = Self::client_size(w);
            let lay = self.strip_layout(cw);
            let i = (self.folder.index as isize + delta).clamp(0, lay.len() as isize - 1) as usize;
            if let Some((y, _)) = lay.get(i) {
                self.strip.scroll = *y;
                self.strip_update(w);
            }
            return;
        }
        let step = if self.mode == Mode::Comic { delta * 2 } else { delta };
        if self.folder.step(step).is_some() {
            self.show_current(w);
        }
    }

    fn on_key(&mut self, w: Win, vk: u32) -> bool {
        // SAFETY: plain key-state query.
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        self.on_key_with(w, vk, ctrl)
    }

    /// Registers LBF View with Windows (per user) and opens Settings → Default apps, where the user decides.
    fn make_default(&mut self, w: Win) {
        match with_registration(|a| lbf_shell::defaults::register(lbf_shell::defaults::SOFTWARE, a)) {
            Some(Ok(())) => {
                let _ = lbf_shell::defaults::open_settings(REG_NAME);
                if let Some(b) = self.make_default.take() {
                    b.destroy();
                }
            }
            Some(Err(e)) => dialogs::message(Some(w.hwnd), &e.message(), TOOL.name, dialogs::Icon::Error),
            None => {}
        }
    }

    /// The right-click menu: everything the keyboard does, with its keys shown.
    fn context_menu(&mut self, w: Win) {
        let check = |b: bool, s: String| if b { format!("✓ {s}") } else { s };
        let has_image = self.current.is_some();
        let mut items: Vec<Option<(u16, String)>> = vec![Some((CMD_OPEN, tr("cmd-open")))];
        if has_image {
            items.extend([
                Some((CMD_COPY, tr("cmd-copy"))),
                Some((CMD_DELETE, tr("cmd-delete"))),
                None,
                Some((CMD_COMIC, check(self.mode == Mode::Comic, tr("cmd-comic")))),
                Some((CMD_WEBTOON, check(self.mode == Mode::Webtoon, tr("cmd-webtoon")))),
                Some((CMD_RTL, check(self.settings.comic_rtl, tr("cmd-rtl")))),
            ]);
            if let Some(a) = &self.anim {
                items.push(Some((CMD_PLAY, check(a.playing, tr("cmd-play")))));
            }
        }
        items.extend([Some((CMD_FULL, check(self.fullscreen.is_some(), tr("cmd-full")))), None, Some((CMD_DEFAULT_APP, tr("cmd-default-app")))]);
        if is_registered() {
            items.push(Some((CMD_UNREGISTER, tr("cmd-unregister"))));
        }
        items.extend([None, Some((CMD_ABOUT, tr("about")))]);
        let refs: Vec<lbf_ui::tray::MenuItem> = items.iter().map(|i| i.as_ref().map(|(id, s)| (*id, s.as_str()))).collect();
        let Some(c) = lbf_ui::tray::popup_menu(w.hwnd, &refs) else { return };
        match c {
            CMD_OPEN => {
                self.on_key_with(w, 0x4F, true);
            }
            CMD_COPY => {
                self.on_key_with(w, 0x43, true);
            }
            CMD_DELETE => {
                self.on_key_with(w, 0x2E, false);
            }
            CMD_COMIC => self.set_mode(w, Mode::Comic),
            CMD_WEBTOON => self.set_mode(w, Mode::Webtoon),
            CMD_RTL => {
                self.on_key_with(w, 0x52, false);
            }
            CMD_PLAY => self.toggle_play(w),
            CMD_FULL => self.toggle_fullscreen(w),
            CMD_DEFAULT_APP => self.make_default(w),
            CMD_UNREGISTER => match with_registration(|a| lbf_shell::defaults::unregister(lbf_shell::defaults::SOFTWARE, a)) {
                Some(Ok(())) => dialogs::message(Some(w.hwnd), &tr("unregistered"), TOOL.name, dialogs::Icon::Info),
                Some(Err(e)) => dialogs::message(Some(w.hwnd), &e.message(), TOOL.name, dialogs::Icon::Error),
                None => {}
            },
            CMD_ABOUT => {
                let text = tr_args("about-text", &[("name", Arg::from(TOOL.name)), ("version", Arg::from(TOOL.version))]);
                dialogs::message(Some(w.hwnd), &text, &tr("about"), dialogs::Icon::Info);
            }
            _ => {}
        }
    }

    fn on_key_with(&mut self, w: Win, vk: u32, ctrl: bool) -> bool {
        let (cw, ch) = Self::client_size(w);
        if self.mode == Mode::Webtoon {
            match vk {
                0x26 => {
                    return {
                        self.strip_scroll(w, -ch * 0.12);
                        true
                    };
                }
                0x28 => {
                    return {
                        self.strip_scroll(w, ch * 0.12);
                        true
                    };
                }
                0x21 | 0x08 => {
                    return {
                        self.strip_scroll(w, -ch * 0.9);
                        true
                    };
                }
                0x22 | 0x20 => {
                    return {
                        self.strip_scroll(w, ch * 0.9);
                        true
                    };
                }
                0x24 => {
                    return {
                        self.strip.scroll = 0.0;
                        self.strip_update(w);
                        true
                    };
                }
                0x23 => {
                    return {
                        self.strip.scroll = f32::MAX;
                        self.strip_update(w);
                        true
                    };
                }
                _ => {}
            }
        }
        // Comic pages read right to left: the left arrow goes forward.
        let flip: isize = if self.mode == Mode::Comic && self.settings.comic_rtl { -1 } else { 1 };
        match vk {
            0x25 => self.navigate(w, -flip),
            0x27 => self.navigate(w, flip),
            0x21 | 0x08 => self.navigate(w, -1), // PageUp, Backspace
            0x22 | 0x20 => self.navigate(w, 1),  // PageDown, Space
            0x43 if !ctrl => self.set_mode(w, Mode::Comic),
            0x57 if !ctrl => self.set_mode(w, Mode::Webtoon),
            0x52 if !ctrl => {
                self.settings.comic_rtl = !self.settings.comic_rtl;
                w.invalidate();
            }
            0x50 => self.toggle_play(w),
            0xBC => self.anim_step(w, -1), // ,
            0xBE => self.anim_step(w, 1),  // .
            0x24 => {
                if self.folder.go(0).is_some() {
                    self.show_current(w)
                }
            }
            0x23 => {
                let last = self.folder.files.len().saturating_sub(1);
                if self.folder.go(last).is_some() {
                    self.show_current(w)
                }
            }
            0x6B | 0xBB => self.zoom_at(w, 1.25, cw / 2.0, ch / 2.0), // + (numpad / =)
            0x6D | 0xBD => self.zoom_at(w, 0.8, cw / 2.0, ch / 2.0),  // -
            0x30 | 0x60 => {
                self.fit = true;
                self.apply_fit(w);
                self.update_title(w);
                w.invalidate();
            }
            0x31 | 0x61 => self.actual_size(w, cw / 2.0, ch / 2.0),
            0x7A | 0x46 if !ctrl => self.toggle_fullscreen(w), // F11, F
            0x1B => {
                if self.fullscreen.is_some() {
                    self.toggle_fullscreen(w);
                }
            }
            0x2E => self.delete_current(w),
            0x4F if ctrl => {
                let spec: String = EXTENSIONS.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";");
                let (fi, fa) = (tr("filter-images"), tr("filter-all"));
                if let Some(f) = dialogs::open_files(Some(w.hwnd), &tr("dialog-open"), &[(&fi, &spec), (&fa, "*.*")], false).into_iter().next() {
                    self.open(w, &f);
                }
            }
            0x43 if ctrl => {
                if let Some(p) = self.folder.current()
                    && let Some(c) = lbf_win::clipboard::Opened::open(Some(w.hwnd))
                {
                    c.empty();
                    c.set_files(&[p.display().to_string()]);
                }
            }
            _ => return false,
        }
        true
    }
}

impl Handler for App {
    fn on_command(&mut self, w: Win, id: u16, _code: u16) {
        if id == ID_MAKE_DEFAULT {
            self.make_default(w);
        }
    }

    fn on_create(&mut self, w: Win) {
        // The image canvas is never mirrored (mouse maths and pixels stay left-to-right).
        // SAFETY: style change on our own window.
        unsafe {
            let ex = GetWindowLongPtrW(w.hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(w.hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYOUTRTL.0 as isize));
        }
        self.canvas = Canvas::new();
        // Centered, several lines (SS_CENTER | SS_NOPREFIX). The window is not mirrored, so Persian text needs RTL reading.
        let empty = Ctl::raw(w, "STATIC", &tr("empty"), 0x01 | 0x80, 0, ID_EMPTY);
        empty.set_color(Some(TextColor::Muted));
        let rtl = lbf_i18n::is_rtl();
        if rtl {
            empty.set_rtl_reading(false);
        }
        self.empty = Some(empty);
        // Offer to become the photo viewer on the empty screen; LBF_VIEW_OFFER=1 shows it in portable test builds.
        let chosen = [".jpg", ".png"].iter().any(|e| lbf_shell::defaults::current_choice(e).as_deref() == Some(PROGID));
        if std::env::var_os("LBF_VIEW_OFFER").is_some() || (!self.paths.portable && !chosen && !is_registered()) {
            let b = Ctl::button(w, ID_MAKE_DEFAULT, &tr("cmd-default-app"));
            if rtl {
                b.set_rtl_reading(false);
            }
            self.make_default = Some(b);
        }
        with_registration(|a| lbf_shell::defaults::follow_exe(lbf_shell::defaults::SOFTWARE, a));
        self.start_worker(w);
        self.dpi = w.dpi();
        if let Some(f) = self.initial.take() {
            self.open(w, &f);
        }
        if self.settings.mode != Mode::Single && !self.folder.files.is_empty() {
            let m = self.settings.mode;
            self.set_mode(w, m);
        }
    }

    fn layout(&mut self, w: Win, client: Rect) {
        self.dpi = w.dpi();
        if let Some(c) = &self.canvas {
            c.resize(client.w.max(1) as u32, client.h.max(1) as u32);
        }
        if let Some(e) = &self.empty {
            let lw = (client.w - w.s(40)).max(w.s(100));
            e.set_rect(Rect::new((client.w - lw) / 2, client.h / 2 - w.s(30), lw, w.s(60)));
        }
        if let Some(b) = &self.make_default {
            let bw = b.preferred_width() + w.s(32);
            b.set_rect(Rect::new((client.w - bw) / 2, client.h / 2 + w.s(40), bw, w.s(32)));
        }
        if self.fit {
            self.apply_fit(w);
        }
        if self.mode == Mode::Webtoon && !self.strip.sizes.is_empty() {
            self.strip_update(w);
        }
        w.invalidate();
    }

    fn on_message(&mut self, w: Win, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                let r = w.client_rect();
                let p = lbf_ui::theme::palette();
                let c = p.bg.0;
                let bg = ((c & 0xFF) as f32 / 255.0, ((c >> 8) & 0xFF) as f32 / 255.0, ((c >> 16) & 0xFF) as f32 / 255.0);
                let (cw, ch) = (r.w as f32, r.h as f32);
                // What is on screen: an animation frame, the picture, two comic pages, or a stretch of the strip.
                let frames = self.anim.as_ref().map(|a| (Arc::clone(&a.frames), a.at));
                let held: Vec<(Arc<Image>, View)> = match self.mode {
                    Mode::Comic => self.comic_items(cw, ch),
                    Mode::Webtoon => self.strip_items(cw),
                    Mode::Single => self.current.as_ref().map(|(_, i)| vec![(Arc::clone(i), self.view)]).unwrap_or_default(),
                };
                let mut items: Vec<(&Image, View)> = held.iter().map(|(i, v)| (i.as_ref(), *v)).collect();
                if let (Some((f, at)), Mode::Single) = (&frames, self.mode)
                    && let Some(first) = items.first_mut()
                {
                    first.0 = &f[*at].image;
                }
                if let Some(canvas) = &mut self.canvas {
                    canvas.draw(w.hwnd, (r.w.max(1) as u32, r.h.max(1) as u32), bg, &items);
                }
                // SAFETY: validating our own client area after drawing.
                unsafe {
                    let _ = ValidateRect(Some(w.hwnd), None);
                }
                Some(LRESULT(0))
            }
            WM_ERASEBKGND => Some(LRESULT(1)),
            WM_GETDLGCODE => Some(LRESULT(0x0004 | 0x0001 | 0x0080)), // all keys, arrows, chars
            WM_KEYDOWN => self.on_key(w, wparam.0 as u32).then_some(LRESULT(0)),
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0;
                match self.mode {
                    Mode::Webtoon => {
                        self.strip_scroll(w, -delta * 120.0 * (self.dpi as f32 / 96.0));
                        return Some(LRESULT(0));
                    }
                    Mode::Comic => {
                        self.navigate(w, if delta < 0.0 { 1 } else { -1 });
                        return Some(LRESULT(0));
                    }
                    Mode::Single => {}
                }
                let (sx, sy) = lparam_xy(lparam);
                let mut pt = POINT { x: sx, y: sy };
                // SAFETY: coordinate conversion for our window.
                unsafe {
                    let _ = ScreenToClient(w.hwnd, &mut pt);
                }
                self.zoom_at(w, 1.2f32.powf(delta), pt.x as f32, pt.y as f32);
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let (x, y) = lparam_xy(lparam);
                self.drag = Some((x, y, self.view.x, if self.mode == Mode::Webtoon { self.strip.scroll } else { self.view.y }));
                // SAFETY: capture for our own window.
                unsafe {
                    SetCapture(w.hwnd);
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                if let Some((sx, sy, vx, vy)) = self.drag {
                    let (x, y) = lparam_xy(lparam);
                    if self.mode == Mode::Webtoon {
                        // Drag the strip: vy holds the scroll at the start.
                        self.strip.scroll = vy - (y - sy) as f32;
                        self.strip_update(w);
                        return Some(LRESULT(0));
                    }
                    self.view.x = vx + (x - sx) as f32;
                    self.view.y = vy + (y - sy) as f32;
                    self.fit = false;
                    w.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                self.drag = None;
                // SAFETY: releasing our capture.
                unsafe {
                    let _ = ReleaseCapture();
                }
                Some(LRESULT(0))
            }
            WM_CONTEXTMENU => {
                self.context_menu(w);
                Some(LRESULT(0))
            }
            WM_LBUTTONDBLCLK => {
                let (x, y) = lparam_xy(lparam);
                if self.fit {
                    self.actual_size(w, x as f32, y as f32);
                } else {
                    self.fit = true;
                    self.apply_fit(w);
                    self.update_title(w);
                    w.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_XBUTTONUP => {
                let back = ((wparam.0 >> 16) & 0xFFFF) == 1;
                self.navigate(w, if back { -1 } else { 1 });
                Some(LRESULT(1))
            }
            _ => None,
        }
    }

    fn on_app(&mut self, w: Win, msg: u32, _wparam: WPARAM, lparam: LPARAM) {
        if msg == MSG_DECODED {
            // SAFETY: MSG_DECODED is only posted with `Decoded`.
            let d = unsafe { lbf_ui::post::take::<Decoded>(lparam) };
            self.on_decoded(w, d);
        } else if msg == MSG_FRAMES {
            // SAFETY: posted with (PathBuf, Vec<Frame>).
            let (p, frames) = unsafe { lbf_ui::post::take::<(PathBuf, Vec<Frame>)>(lparam) };
            self.on_frames(w, p, frames);
        } else if msg == MSG_SIZES {
            // SAFETY: posted with Vec<Option<(u32, u32)>>.
            let sizes = unsafe { lbf_ui::post::take::<Vec<Option<(u32, u32)>>>(lparam) };
            if self.mode == Mode::Webtoon && sizes.len() == self.folder.files.len() {
                self.strip.sizes = sizes;
                // Start at the picture that was open.
                let (cw, _) = Self::client_size(w);
                self.strip.scroll = self.strip_layout(cw).get(self.folder.index).map(|(y, _)| *y).unwrap_or(0.0);
                self.set_empty(None);
                self.strip_update(w);
            }
        } else if msg == MSG_STRIP {
            // SAFETY: posted with (usize, Option<Arc<Image>>).
            let (i, img) = unsafe { lbf_ui::post::take::<(usize, Option<Arc<Image>>)>(lparam) };
            self.strip.requested.retain(|k| *k != i);
            if self.mode == Mode::Webtoon
                && let Some(img) = img
            {
                self.strip.images.push((i, img));
                w.invalidate();
            }
        }
    }

    fn on_timer(&mut self, w: Win, id: usize) {
        if id == TIMER_ANIM {
            self.anim_step(w, 1);
        }
    }

    fn on_drop_files(&mut self, w: Win, files: Vec<PathBuf>) {
        if let Some(f) = files.into_iter().find(|f| decode::is_image(f)) {
            self.open(w, &f);
        }
    }

    fn on_theme_changed(&mut self, w: Win) {
        w.invalidate();
    }

    fn on_close(&mut self, w: Win) -> bool {
        if self.fullscreen.is_some() {
            self.toggle_fullscreen(w);
        }
        let p = w.placement();
        self.settings.window = Some(WindowPos { x: p.x, y: p.y, w: p.w, h: p.h, maximized: p.maximized });
        let _ = cfg::save(&self.paths.settings_file(), &self.settings);
        true
    }
}
