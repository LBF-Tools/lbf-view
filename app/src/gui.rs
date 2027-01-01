// SPDX-License-Identifier: MIT
//! The LBF View window: navigation, zoom/pan, full screen, prefetching; animated GIFs; comic books; comic mode (two
//! pages, either reading direction) and webtoon mode (the folder or book as one vertical strip).

use crate::TOOL;
use crate::book::{self, COMIC_EXTENSIONS};
use crate::canvas::{Canvas, View};
use crate::decode::{self, ColorTarget, EXTENSIONS, Frame, Image, Loader};
use crate::folder::Folder;
use crate::spread;
use lbf_core::{AppPaths, settings as cfg};
use lbf_i18n::{Arg, num, tr, tr_args};
use lbf_ui::dialogs;
use lbf_ui::layout::Rect;
use lbf_ui::theme::TextColor;
use lbf_ui::window::{self, Placement, WindowSpec};
use lbf_ui::{Ctl, Handler, Win};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromWindow, ScreenToClient, ValidateRect};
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
const COMIC_PROGID: &str = "LBF.View.Comic";
const REG_NAME: &str = "LBF View";

/// Runs `f` with LBF View's registration description (this exe, localized names, every image and comic type it opens).
fn with_registration<R>(f: impl FnOnce(&lbf_shell::defaults::App, &[lbf_shell::defaults::FileType]) -> R) -> Option<R> {
    let exe = std::env::current_exe().ok()?;
    let (description, type_name, comic_name) = (tr("app-description"), tr("file-type-image"), tr("file-type-comic"));
    let dotted: Vec<String> = EXTENSIONS.iter().map(|e| format!(".{e}")).collect();
    let exts: Vec<&str> = dotted.iter().map(String::as_str).collect();
    let app = lbf_shell::defaults::App {
        name: REG_NAME,
        key: r"LBF Tools\LBF View",
        description: &description,
        exe: &exe,
        progid: PROGID,
        type_name: &type_name,
        extensions: &exts,
    };
    Some(f(&app, &[lbf_shell::defaults::FileType { progid: COMIC_PROGID, type_name: &comic_name, extensions: COMIC_EXTENSIONS }]))
}

fn is_registered() -> bool {
    with_registration(|a, t| lbf_shell::defaults::is_registered_with(lbf_shell::defaults::SOFTWARE, a, t)).unwrap_or(false)
}

/// How many books' reading positions are kept.
const MAX_BOOKS: usize = 200;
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
    /// Which strip this is: answers from worker threads for an earlier one are dropped.
    id: u64,
    /// The picture to start at once the sizes are known.
    start: usize,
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

/// Where reading a comic book stopped, and how it was read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct BookPos {
    path: String,
    page: usize,
    mode: Mode,
    rtl: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    /// Show pictures in the colours of the screen (their profile → the screen's profile).
    color: bool,
    /// For folders.
    mode: Mode,
    /// For comic books read for the first time.
    book_mode: Mode,
    /// Comic pages read right to left (manga, Persian comics).
    comic_rtl: bool,
    window: Option<WindowPos>,
    /// Most recently read first.
    books: Vec<BookPos>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { color: true, mode: Mode::Single, book_mode: Mode::Comic, comic_rtl: false, window: None, books: vec![] }
    }
}

/// Puts `pos` first, replacing an older entry for the same book.
fn put_book(books: &mut Vec<BookPos>, pos: BookPos) {
    books.retain(|b| b.path.to_lowercase() != pos.path.to_lowercase());
    books.insert(0, pos);
    books.truncate(MAX_BOOKS);
}

struct Decoded {
    loader: Loader,
    path: PathBuf,
    /// None: skipped, because the reader had already moved on.
    result: Option<Result<Arc<Image>, String>>,
}

struct App {
    paths: AppPaths,
    settings: Settings,
    initial: Option<PathBuf>,
    folder: Folder,
    current: Option<(PathBuf, Arc<Image>)>,
    cache: Vec<(PathBuf, Arc<Image>)>,
    requested: Vec<PathBuf>,
    /// The pictures worth decoding now; the worker skips requests that are no longer in here.
    wanted: Arc<Mutex<Vec<PathBuf>>>,
    worker: Option<Sender<(Loader, PathBuf)>>,
    /// The colours of the monitor the window is on (None: colour management is off).
    color: Option<Arc<ColorTarget>>,
    monitor: HMONITOR,
    /// Reading direction of comic mode.
    rtl: bool,
    /// Books read in this window.
    read: Vec<BookPos>,
    canvas: Option<Canvas>,
    view: View,
    fit: bool,
    /// Wheel movement that is not a whole step yet (touchpads send many small ones).
    wheel: f32,
    /// The current picture could not be opened.
    broken: bool,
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
        wanted: Arc::default(),
        worker: None,
        color: None,
        monitor: HMONITOR::default(),
        rtl: false,
        read: vec![],
        canvas: None,
        view: View { x: 0.0, y: 0.0, scale: 1.0 },
        fit: true,
        wheel: 0.0,
        broken: false,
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

/// Position of a side of the picture so that some of it can be seen in a window of size `room`.
fn in_sight(at: f32, size: f32, room: f32) -> f32 {
    let least = 48f32.min(size).min(room);
    at.clamp(least - size, room - least)
}

/// Adds a wheel movement and takes out the whole steps. Turning back starts afresh.
fn whole_steps(sum: &mut f32, delta: f32) -> isize {
    if *sum * delta < 0.0 {
        *sum = 0.0;
    }
    *sum += delta;
    let whole = sum.trunc();
    *sum -= whole;
    whole as isize
}

fn lparam_xy(l: LPARAM) -> (i32, i32) {
    ((l.0 & 0xFFFF) as i16 as i32, ((l.0 >> 16) & 0xFFFF) as i16 as i32)
}

impl App {
    fn start_worker(&mut self, w: Win) {
        let (tx, rx) = channel::<(Loader, PathBuf)>();
        let ui = w.handle();
        let wanted = Arc::clone(&self.wanted);
        // Cap decoded size at twice the largest screen side (memory-bounded; enough for 2× zoom).
        let area = window::work_area_at(0, 0);
        let max_side = ((area.w.max(area.h) * 2) as u32).clamp(4096, 8192);
        // Two take turns, so that a huge picture does not hold up the next one.
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..2 {
            let (rx, wanted) = (Arc::clone(&rx), Arc::clone(&wanted));
            std::thread::spawn(move || {
                let _com = lbf_win::com::ComGuard::mta();
                let next = || rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
                while let Ok((loader, path)) = next() {
                    let skip = !wanted.lock().unwrap_or_else(|e| e.into_inner()).contains(&path);
                    let result = (!skip).then(|| loader.image(&path, max_side, max_side).map(Arc::new));
                    ui.post(MSG_DECODED, Decoded { loader, path, result });
                }
            });
        }
        self.worker = Some(tx);
    }

    fn request(&mut self, p: &Path) {
        if self.cache.iter().any(|(c, _)| c == p) || self.requested.iter().any(|r| r == p) {
            return;
        }
        self.requested.push(p.to_path_buf());
        if let Some(tx) = &self.worker {
            let _ = tx.send((self.loader(), p.to_path_buf()));
        }
    }

    fn loader(&self) -> Loader {
        Loader { book: self.folder.book.clone(), color: self.color.clone() }
    }

    /// Forgets every loaded picture (another folder or book, or a screen with other colours).
    fn drop_pictures(&mut self) {
        self.cache.clear();
        self.requested.clear();
        self.current = None;
        self.anim = None;
        if let Some(c) = &mut self.canvas {
            c.invalidate_bitmap();
        }
    }

    fn open(&mut self, w: Win, file: &Path) {
        self.remember_book();
        self.drop_pictures();
        match Folder::open(file) {
            Ok(f) => self.folder = f,
            Err(msg) => {
                self.folder = Folder::default();
                self.enter_mode(w, Mode::Single);
                let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.set_empty(Some(tr_args("error-open", &[("file", Arg::from(lbf_i18n::ltr(&name))), ("msg", Arg::from(msg))])));
                self.update_title(w);
                return;
            }
        }
        self.rtl = self.settings.comic_rtl;
        let mut mode = self.settings.mode;
        if let Some(b) = &self.folder.book {
            // Go on where the reader stopped.
            let key = b.path.display().to_string().to_lowercase();
            mode = self.settings.book_mode;
            if let Some(p) = self.read.iter().chain(&self.settings.books).find(|p| p.path.to_lowercase() == key) {
                (mode, self.rtl) = (p.mode, p.rtl);
                self.folder.index = p.page.min(self.folder.files.len() - 1);
            }
        }
        self.enter_mode(w, mode);
    }

    /// Notes the reading position of the open book. A book read to its end starts over next time.
    fn remember_book(&mut self) {
        let Some(b) = &self.folder.book else { return };
        let on_screen = if self.mode == Mode::Comic { self.pages_shown() } else { 1 };
        let page = if self.folder.index + on_screen >= self.folder.files.len() { 0 } else { self.folder.index };
        let pos = BookPos { path: b.path.display().to_string(), page, mode: self.mode, rtl: self.rtl };
        put_book(&mut self.read, pos);
    }

    /// Follows the window to another monitor (or a monitor to another profile); reloads if the colours differ.
    fn check_screen(&mut self, w: Win, force: bool) {
        // SAFETY: plain query for our own window.
        let monitor = unsafe { MonitorFromWindow(w.hwnd, MONITOR_DEFAULTTONEAREST) };
        if !self.settings.color || (monitor == self.monitor && !force) {
            return;
        }
        self.monitor = monitor;
        let color = decode::screen_colors(monitor);
        if self.color.as_deref() == Some(&color) {
            return;
        }
        self.color = Some(Arc::new(color));
        if !self.folder.files.is_empty() {
            self.drop_pictures();
            self.enter_mode(w, self.mode);
        }
    }

    // ---- comic pages ------------------------------------------------------------------

    /// A picture wider than high; false while it is not loaded.
    fn is_wide(&self, i: usize) -> bool {
        self.folder.files.get(i).and_then(|p| self.cache.iter().find(|(c, _)| c == p)).is_some_and(|(_, img)| img.orig_width > img.orig_height)
    }

    fn pages_shown(&self) -> usize {
        spread::shown(self.folder.index, self.folder.files.len(), self.folder.book.is_some(), |i| self.is_wide(i))
    }

    /// The pictures to have ready around the current one.
    fn neighbours(&self) -> Vec<PathBuf> {
        // Comic mode: the facing page, the next pair and the previous pair.
        if self.mode == Mode::Comic { self.folder.neighbours(2, 3) } else { self.folder.neighbours(1, 1) }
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
        self.broken = false;
        let near = self.neighbours();
        *self.wanted.lock().unwrap_or_else(|e| e.into_inner()) = near.iter().cloned().chain([p.clone()]).collect();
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
            // The picture before it must not stay under the new name.
            self.current = None;
            self.set_empty(Some(tr("loading")));
            self.request(&p);
        }
        for n in near {
            self.request(&n);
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
        let (h, path, loader) = (w.handle(), p.to_path_buf(), self.loader());
        std::thread::spawn(move || {
            let _com = lbf_win::com::ComGuard::mta();
            let frames = loader.frames(&path, 8192, MAX_ANIM_BYTES);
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

    /// Switches a mode on, or off again. Folders and books each keep their own.
    fn set_mode(&mut self, w: Win, mode: Mode) {
        let mode = if self.mode == mode { Mode::Single } else { mode };
        if self.folder.book.is_some() {
            self.settings.book_mode = mode;
        } else {
            self.settings.mode = mode;
        }
        self.enter_mode(w, mode);
    }

    fn enter_mode(&mut self, w: Win, mode: Mode) {
        self.mode = mode;
        self.anim = None;
        w.kill_timer(TIMER_ANIM);
        if let Some(c) = &mut self.canvas {
            c.invalidate_bitmap();
        }
        self.strip = Strip { id: self.strip.id + 1, start: self.folder.index, ..Default::default() };
        if mode == Mode::Webtoon && !self.folder.files.is_empty() {
            self.set_empty(Some(tr("loading")));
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
        let two = self.pages_shown() == 2;
        let facing = if two { self.folder.files.get(self.folder.index + 1).and_then(find) } else { None };
        let loaded = facing.is_some();
        // While the facing page loads, its place is kept (as large as this page), so nothing jumps when it arrives.
        let b = facing.or_else(|| two.then(|| Arc::clone(&a)));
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
        let rtl = self.rtl;
        let ya = (ch - a.height as f32 * sa) / 2.0;
        let mut v = vec![(Arc::clone(&a), View { x: if rtl { x0 + wb } else { x0 }, y: ya, scale: sa })];
        if let Some(b) = b.filter(|_| loaded) {
            let yb = (ch - b.height as f32 * sb) / 2.0;
            v.push((b, View { x: if rtl { x0 } else { x0 + wa }, y: yb, scale: sb }));
        }
        v
    }

    // ---- webtoon strip ------------------------------------------------------------------

    fn start_strip(&mut self, w: Win) {
        let files = self.folder.files.clone();
        self.strip.sizes = vec![None; files.len()];
        let (h, id, loader) = (w.handle(), self.strip.id, self.loader());
        std::thread::spawn(move || {
            let _com = lbf_win::com::ComGuard::mta();
            let sizes: Vec<Option<(u32, u32)>> = files.iter().map(|p| loader.size(p)).collect();
            h.post(MSG_SIZES, (id, sizes));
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
            let (h, id, loader) = (w.handle(), self.strip.id, self.loader());
            std::thread::spawn(move || {
                let _com = lbf_win::com::ComGuard::mta();
                // Full strip width, as tall as Direct2D allows.
                let img = loader.image(&p, tw.max(64), 16384).ok().map(Arc::new);
                h.post(MSG_STRIP, (id, i, img));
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
        if !d.loader.same(&self.loader()) {
            return; // from the previous book, or in the colours of another screen
        }
        self.requested.retain(|r| *r != d.path);
        // Keep only the current image and its neighbours.
        let mut keep = self.neighbours();
        keep.extend(self.folder.current().cloned());
        let Some(result) = d.result else {
            // Skipped, but the reader came back meanwhile.
            if keep.contains(&d.path) {
                self.request(&d.path);
            }
            return;
        };
        match result {
            Ok(img) => {
                self.cache.retain(|(p, _)| keep.contains(p));
                // Bitmaps are found by the address of their picture, and this one may sit where a dropped one was.
                if let Some(c) = &mut self.canvas {
                    c.invalidate_bitmap();
                }
                self.cache.push((d.path.clone(), img));
                if self.folder.current() == Some(&d.path) && self.current.as_ref().is_none_or(|(p, _)| *p != d.path) {
                    self.show_current(w);
                } else if self.mode == Mode::Comic {
                    w.invalidate(); // perhaps the facing page
                }
            }
            Err(msg) => {
                if self.folder.current() == Some(&d.path) {
                    let file = d.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.current = None;
                    self.broken = true;
                    let msg = if msg == lbf_imaging::NOT_A_PICTURE { tr("not-a-picture") } else { msg };
                    self.set_empty(Some(tr_args("error-open", &[("file", Arg::from(lbf_i18n::ltr(&file))), ("msg", Arg::from(msg))])));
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
        // The open book, or the picture while it is loading or part of the strip: the name without size and zoom.
        let shown = self.current.as_ref().filter(|(p, _)| self.mode != Mode::Webtoon && self.folder.current() == Some(p));
        let plain = self.folder.book.as_ref().map(|b| &b.path).or(self.folder.current().filter(|_| shown.is_none()));
        if let Some(path) = plain {
            let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let t = tr_args(
                "title-book",
                &[
                    ("file", Arg::from(lbf_i18n::ltr(&file))),
                    ("index", Arg::Str(num(self.folder.index + 1))),
                    ("count", Arg::Str(num(self.folder.files.len()))),
                ],
            );
            w.set_title(&format!("{t} — {}", TOOL.name));
            return;
        }
        let Some((p, img)) = shown else {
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
        self.keep_in_sight(w);
        self.fit = false;
        self.update_title(w);
        w.invalidate();
    }

    /// A part of the picture always stays in the window.
    fn keep_in_sight(&mut self, w: Win) {
        let Some((_, img)) = &self.current else { return };
        let (cw, ch) = Self::client_size(w);
        self.view.x = in_sight(self.view.x, img.width as f32 * self.view.scale, cw);
        self.view.y = in_sight(self.view.y, img.height as f32 * self.view.scale, ch);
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
        if self.folder.book.is_some() {
            return; // pages of a book are not files
        }
        let Some(p) = self.folder.current().cloned() else { return };
        // Never a picture that is not on the screen (yet). One that cannot be opened is named there.
        let on_screen = match self.mode {
            Mode::Webtoon => self.strip.images.iter().any(|(i, _)| *i == self.folder.index),
            _ => self.broken || self.current.as_ref().is_some_and(|(c, _)| *c == p),
        };
        if !on_screen {
            return;
        }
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
            } else if self.mode == Mode::Webtoon {
                self.enter_mode(w, Mode::Webtoon); // every picture after it moves up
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
        let step = match (self.mode, delta > 0) {
            (Mode::Comic, true) => self.pages_shown() as isize,
            // At the first page: 1 goes round in a folder and nowhere in a book.
            (Mode::Comic, false) => -(spread::back(self.folder.index, self.folder.book.is_some(), |i| self.is_wide(i)).max(1) as isize),
            _ => delta,
        };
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
        match with_registration(|a, t| lbf_shell::defaults::register_with(lbf_shell::defaults::SOFTWARE, a, t)) {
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
        let has_image = !self.folder.files.is_empty();
        let mut items: Vec<Option<(u16, String)>> = vec![Some((CMD_OPEN, tr("cmd-open")))];
        if has_image {
            items.push(Some((CMD_COPY, tr("cmd-copy"))));
            if self.folder.book.is_none() {
                items.push(Some((CMD_DELETE, tr("cmd-delete"))));
            }
            items.extend([
                None,
                Some((CMD_COMIC, check(self.mode == Mode::Comic, tr("cmd-comic")))),
                Some((CMD_WEBTOON, check(self.mode == Mode::Webtoon, tr("cmd-webtoon")))),
                Some((CMD_RTL, check(self.rtl, tr("cmd-rtl")))),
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
            CMD_UNREGISTER => match with_registration(|a, t| lbf_shell::defaults::unregister_with(lbf_shell::defaults::SOFTWARE, a, t)) {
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
        let flip: isize = if self.mode == Mode::Comic && self.rtl { -1 } else { 1 };
        match vk {
            0x25 => self.navigate(w, -flip),
            0x27 => self.navigate(w, flip),
            0x21 | 0x08 => self.navigate(w, -1), // PageUp, Backspace
            0x22 | 0x20 => self.navigate(w, 1),  // PageDown, Space
            0x43 if !ctrl => self.set_mode(w, Mode::Comic),
            0x57 if !ctrl => self.set_mode(w, Mode::Webtoon),
            0x52 if !ctrl => {
                self.rtl = !self.rtl;
                self.settings.comic_rtl = self.rtl;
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
                let spec = |e: &[&str]| e.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";");
                let (images, books) = (spec(EXTENSIONS), spec(book::EXTENSIONS));
                let both = format!("{images};{books}");
                let (fb, fi, fc, fa) = (tr("filter-both"), tr("filter-images"), tr("filter-comics"), tr("filter-all"));
                let filters: [(&str, &str); 4] = [(&fb, &both), (&fi, &images), (&fc, &books), (&fa, "*.*")];
                if let Some(f) = dialogs::open_files(Some(w.hwnd), &tr("dialog-open"), &filters, false).into_iter().next() {
                    self.open(w, &f);
                }
            }
            0x43 if ctrl => {
                if let Some(p) = self.folder.book.as_ref().map(|b| &b.path).or(self.folder.current())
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
        with_registration(|a, t| lbf_shell::defaults::follow_exe_with(lbf_shell::defaults::SOFTWARE, a, t));
        self.start_worker(w);
        self.dpi = w.dpi();
        self.check_screen(w, true);
        if let Some(f) = self.initial.take() {
            self.open(w, &f);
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
            WM_MOVE | WM_DISPLAYCHANGE if self.canvas.is_some() => {
                self.check_screen(w, msg == WM_DISPLAYCHANGE);
                None
            }
            WM_ENDSESSION if wparam.0 != 0 => {
                // Windows signs out or restarts and does not close windows first: the place in the book is saved now.
                self.on_close(w);
                None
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
                        let turns = whole_steps(&mut self.wheel, delta);
                        for _ in 0..turns.abs() {
                            self.navigate(w, -turns.signum());
                        }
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
                    self.keep_in_sight(w);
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
            // SAFETY: posted with (u64, Vec<Option<(u32, u32)>>).
            let (id, sizes) = unsafe { lbf_ui::post::take::<(u64, Vec<Option<(u32, u32)>>)>(lparam) };
            if self.mode == Mode::Webtoon && id == self.strip.id {
                self.strip.sizes = sizes;
                // Start at the picture that was open.
                let (cw, _) = Self::client_size(w);
                self.strip.scroll = self.strip_layout(cw).get(self.strip.start).map(|(y, _)| *y).unwrap_or(0.0);
                self.set_empty(None);
                self.strip_update(w);
            }
        } else if msg == MSG_STRIP {
            // SAFETY: posted with (u64, usize, Option<Arc<Image>>).
            let (id, i, img) = unsafe { lbf_ui::post::take::<(u64, usize, Option<Arc<Image>>)>(lparam) };
            if id != self.strip.id {
                return;
            }
            if img.is_none() {
                // Cannot be opened: it takes (almost) no room, and stays requested so that it is not tried again and again.
                if let Some(s) = self.strip.sizes.get_mut(i) {
                    *s = Some((1000, 1));
                }
                w.invalidate();
                return;
            }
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
        if let Some(f) = files.into_iter().find(|f| decode::is_image(f) || book::is_book(f) || f.is_dir()) {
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
        // Other LBF View windows may have saved their books since this one started.
        self.remember_book();
        self.settings.books = cfg::load::<Settings>(&self.paths.settings_file()).books;
        for b in self.read.drain(..).rev() {
            put_book(&mut self.settings.books, b);
        }
        let _ = cfg::save(&self.paths.settings_file(), &self.settings);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_wheel_steps_add_up() {
        let mut sum = 0.0;
        let turns: Vec<isize> = [0.125; 8].iter().map(|d| whole_steps(&mut sum, *d)).collect();
        assert_eq!(turns, [0, 0, 0, 0, 0, 0, 0, 1]);
        assert_eq!((whole_steps(&mut sum, 0.9), whole_steps(&mut sum, -0.5), whole_steps(&mut sum, -2.6)), (0, 0, -3));
    }

    #[test]
    fn pictures_stay_in_sight() {
        assert_eq!((in_sight(-5000.0, 1000.0, 800.0), in_sight(5000.0, 1000.0, 800.0), in_sight(30.0, 1000.0, 800.0)), (-952.0, 752.0, 30.0));
        assert_eq!(in_sight(-90.0, 20.0, 800.0), 0.0); // smaller than the least part
    }

    #[test]
    fn books_most_recent_first() {
        let pos = |p: &str, page| BookPos { path: p.into(), page, ..Default::default() };
        let mut v = vec![];
        for i in 0..MAX_BOOKS + 5 {
            put_book(&mut v, pos(&format!(r"C:\Comics\{i}.cbz"), 0));
        }
        put_book(&mut v, pos(r"c:\comics\100.CBZ", 7));
        assert_eq!(v.len(), MAX_BOOKS);
        assert_eq!((v[0].page, v.iter().filter(|b| b.path.to_lowercase().ends_with("\\100.cbz")).count()), (7, 1));
    }

    #[test]
    fn settings_of_older_versions_load() {
        let f = std::env::temp_dir().join(format!("lbfview-settings-{}.toml", std::process::id()));
        std::fs::write(&f, "mode = \"Webtoon\"\ncomic_rtl = true\n\n[window]\nx = 1\ny = 2\nw = 3\nh = 4\nmaximized = false\n").unwrap();
        let mut s: Settings = cfg::load(&f);
        assert!(s.color && s.comic_rtl && s.mode == Mode::Webtoon && s.book_mode == Mode::Comic && s.window.is_some());
        put_book(&mut s.books, BookPos { path: r"C:\کتاب\ج۱.cbz".into(), page: 12, mode: Mode::Comic, rtl: true });
        cfg::save(&f, &s).unwrap();
        assert_eq!(cfg::load::<Settings>(&f).books, s.books);
        let _ = std::fs::remove_file(&f);
    }
}
