//! The screen tools: a still picture of every monitor in a window over them,
//! to drag a box whose text Windows' reader copies, or to pick a pixel's
//! colour with a magnifier.
//!
//! One short-lived thread per use: it takes the picture, runs the window,
//! reads the text and answers once; window, bitmaps and the reader go with it.
//! Plain GDI in physical pixels (the process is per-monitor DPI aware).

use poni_core::settings::ColourFormat;
use poni_core::snip::{beside, colour_text, drag_box, join_words, ocr_picture, spaceless, Box4};
use std::cell::RefCell;
use std::sync::{Arc, Mutex, MutexGuard};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::*;

/// The overlay's window class (the full-screen watcher leaves it alone).
pub const CLASS_NAME: &str = "Hihu.Snip";
const CLASS: PCWSTR = w!("Hihu.Snip");

pub const NO_TEXT: &str = "No text found";
pub const NO_READER: &str = "Windows has no text reader for your languages";

const HINT: &str = "Drag over text \u{b7} Esc cancels";
/// What's left of the picture's light outside the dragged box (%).
const DIM: u32 = 65;
/// The magnifier shows this many pixels a side, the one picked in the middle.
const LOUPE: i32 = 11;
/// Each of them this many pixels big at 100 % scale.
const ZOOM: i32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Text,
    Colour(ColourFormat),
}

/// How a use of the overlay ended. No `Debug`: it may hold the person's text.
pub enum Outcome {
    Cancelled,
    Text(String),
    Colour { rgb: [u8; 3], format: ColourFormat },
    NoText,
    NoReader,
    /// The screen couldn't be pictured or the window not made.
    Failed,
}

#[derive(Default)]
struct Shared {
    /// The overlay's window while it is up, else 0.
    hwnd: isize,
    cancel: bool,
}

/// A running overlay; dropping it leaves the thread to finish.
pub struct Snip {
    pub mode: Mode,
    shared: Arc<Mutex<Shared>>,
}

impl Snip {
    /// Start the thread; `done` hears from it exactly once.
    pub fn start(mode: Mode, done: impl FnOnce(Outcome) + Send + 'static) -> Option<Self> {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let theirs = shared.clone();
        let spawned = std::thread::Builder::new().name("poni-snip".into()).spawn(move || {
            // Also answers if the work below panics, so the app isn't left waiting.
            let mut answer = Answer(Some(done));
            let outcome = run(mode, &theirs);
            answer.send(outcome);
        });
        match spawned {
            Ok(_) => Some(Self { mode, shared }),
            Err(e) => {
                crate::pwarn!("screen tools: no thread: {e}");
                None
            }
        }
    }

    /// Whether the overlay's window is up.
    pub fn open(&self) -> bool {
        lock(&self.shared).hwnd != 0
    }

    /// Close the overlay without copying; too late once it has closed itself.
    pub fn cancel(&self) {
        let mut s = lock(&self.shared);
        s.cancel = true;
        if s.hwnd != 0 {
            unsafe {
                let _ = PostMessageW(HWND(s.hwnd as *mut _), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

struct Answer<F: FnOnce(Outcome)>(Option<F>);

impl<F: FnOnce(Outcome)> Answer<F> {
    fn send(&mut self, o: Outcome) {
        if let Some(f) = self.0.take() {
            f(o);
        }
    }
}

impl<F: FnOnce(Outcome)> Drop for Answer<F> {
    fn drop(&mut self) {
        self.send(Outcome::Failed);
    }
}

fn lock(m: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A memory DC with a top-down 32-bit bitmap selected into it; its pixels
/// can be read and written as BGRA.
struct Dib {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}

impl Dib {
    fn new(w: i32, h: i32) -> Option<Self> {
        if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > 1 << 28 {
            return None;
        }
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok().filter(|_| !bits.is_null());
            let Some(bitmap) = bitmap else {
                let _ = DeleteDC(dc);
                return None;
            };
            let old = SelectObject(dc, bitmap);
            Some(Self { dc, bitmap, old, bits: bits.cast(), w, h })
        }
    }

    fn pixels(&self) -> &[u8] {
        // SAFETY: the section is w * h * 4 bytes and lives as long as self;
        // GDI work on it is on this thread and flushed where it is read.
        unsafe { std::slice::from_raw_parts(self.bits, self.w as usize * self.h as usize * 4) }
    }

    fn pixels_mut(&mut self) -> &mut [u8] {
        // SAFETY: as `pixels`, and self is borrowed mutably.
        unsafe { std::slice::from_raw_parts_mut(self.bits, self.w as usize * self.h as usize * 4) }
    }

    fn rgb(&self, x: i32, y: i32) -> Option<[u8; 3]> {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return None;
        }
        let i = (y as usize * self.w as usize + x as usize) * 4;
        let p = self.pixels();
        Some([p[i + 2], p[i + 1], p[i]])
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.dc);
        }
    }
}

/// A monitor in the picture's coordinates, and its scale.
#[derive(Clone, Copy, Debug)]
struct Screen {
    at: Box4,
    dpi: u32,
}

/// The overlay's picture and what is on it now.
struct Scene {
    mode: Mode,
    /// The screen as it was, and darkened (text mode).
    bright: Dib,
    dim: Option<Dib>,
    back: Dib,
    /// The virtual screen's top-left in screen pixels.
    origin: (i32, i32),
    screens: Vec<Screen>,
    pointer: (i32, i32),
    /// Where the drag started.
    from: Option<(i32, i32)>,
    /// A press that a colour is copied by, on release.
    pressed: bool,
    /// The dragged box, once released.
    chosen: Option<Box4>,
    colour: Option<[u8; 3]>,
}

impl Scene {
    fn screen(&self, p: (i32, i32)) -> Screen {
        let inside = |s: &&Screen| p.0 >= s.at.x && p.0 < s.at.x + s.at.w && p.1 >= s.at.y && p.1 < s.at.y + s.at.h;
        self.screens.iter().find(inside).or(self.screens.first()).copied().unwrap_or(Screen { at: Box4 { x: 0, y: 0, w: self.bright.w, h: self.bright.h }, dpi: 96 })
    }

    fn selection(&self) -> Option<Box4> {
        drag_box(self.from?, self.pointer, self.bright.w, self.bright.h)
    }

    /// The hint's place: along the top of the pointer's monitor.
    fn hint_rect(&self) -> RECT {
        let s = self.screen(self.pointer);
        let px = |v: i32| v * s.dpi as i32 / 96;
        let (w, h) = (px(260), px(36));
        let x = s.at.x + (s.at.w - w) / 2;
        rect(x, s.at.y + px(64), w, h)
    }

    /// The magnifier and the value under it, beside the pointer.
    fn loupe_rect(&self) -> RECT {
        let s = self.screen(self.pointer);
        let px = |v: i32| v * s.dpi as i32 / 96;
        let side = LOUPE * px(ZOOM).max(1);
        // Wide enough for the longest value under the grid.
        let size = ((side + 2).max(px(172)), side + 2 + px(32));
        let (x, y) = beside(self.pointer, size, s.at, px(24));
        rect(x, y, size.0, size.1)
    }

    /// What changes with the pointer or the drag.
    fn changing(&self) -> Vec<RECT> {
        match self.mode {
            Mode::Colour(_) => vec![self.loupe_rect()],
            Mode::Text => match (self.from, self.selection()) {
                (None, _) => vec![self.hint_rect()],
                (Some(_), Some(b)) => vec![rect(b.x - 3, b.y - 3, b.w + 6, b.h + 6)],
                (Some(_), None) => vec![],
            },
        }
    }

    /// Draw `area` of the overlay into the back buffer.
    fn compose(&self, area: RECT) {
        let dc = self.back.dc;
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        unsafe {
            let saved = SaveDC(dc);
            IntersectClipRect(dc, area.left, area.top, area.right, area.bottom);
            let under = self.dim.as_ref().unwrap_or(&self.bright);
            let _ = BitBlt(dc, area.left, area.top, w, h, under.dc, area.left, area.top, SRCCOPY);
            SetBkMode(dc, TRANSPARENT);
            match self.mode {
                Mode::Text => self.compose_text(),
                Mode::Colour(format) => self.compose_loupe(format),
            }
            let _ = RestoreDC(dc, saved);
        }
    }

    unsafe fn compose_text(&self) {
        let dc = self.back.dc;
        if let Some(b) = self.selection() {
            let _ = BitBlt(dc, b.x, b.y, b.w, b.h, self.bright.dc, b.x, b.y, SRCCOPY);
            let edge = if self.screen(self.pointer).dpi >= 144 { 2 } else { 1 };
            let white = CreateSolidBrush(rgb(255, 255, 255));
            for i in 1..=edge {
                FrameRect(dc, &rect(b.x - i, b.y - i, b.w + 2 * i, b.h + 2 * i), white);
            }
            let _ = DeleteObject(white);
        }
        if self.from.is_none() {
            let s = self.screen(self.pointer);
            let r = self.hint_rect();
            round_box(dc, r, rgb(24, 24, 26), r.bottom - r.top);
            text(dc, HINT, r, 14 * s.dpi as i32 / 96, rgb(255, 255, 255), DT_CENTER);
        }
    }

    unsafe fn compose_loupe(&self, format: ColourFormat) {
        let dc = self.back.dc;
        let s = self.screen(self.pointer);
        let px = |v: i32| v * s.dpi as i32 / 96;
        let zoom = px(ZOOM).max(1);
        let side = LOUPE * zoom;
        let r = self.loupe_rect();
        fill(dc, r, rgb(24, 24, 26));
        let (gx, gy) = ((r.left + r.right - side) / 2, r.top + 1);
        let half = LOUPE / 2;
        for j in 0..LOUPE {
            for i in 0..LOUPE {
                // Off the screens it stays black.
                let [cr, cg, cb] = self.bright.rgb(self.pointer.0 + i - half, self.pointer.1 + j - half).unwrap_or([0, 0, 0]);
                // A pixel short each way: the grid.
                fill(dc, rect(gx + i * zoom, gy + j * zoom, zoom - 1, zoom - 1), rgb(cr, cg, cb));
            }
        }
        // The middle one, ringed in white and black to show on anything.
        let mid = rect(gx + half * zoom - 1, gy + half * zoom - 1, zoom + 1, zoom + 1);
        frame(dc, mid, rgb(255, 255, 255));
        for i in 1..=2 {
            frame(dc, rect(mid.left - i, mid.top - i, zoom + 1 + 2 * i, zoom + 1 + 2 * i), rgb(0, 0, 0));
        }
        let colour = self.bright.rgb(self.pointer.0, self.pointer.1).unwrap_or([0, 0, 0]);
        let row = rect(r.left, gy + side + 1, r.right - r.left, r.bottom - (gy + side + 1));
        let sw = px(16);
        let swatch = rect(row.left + px(6), row.top + (row.bottom - row.top - sw) / 2, sw, sw);
        fill(dc, swatch, rgb(colour[0], colour[1], colour[2]));
        frame(dc, swatch, rgb(120, 120, 126));
        let value = colour_text(colour, format);
        let room = rect(swatch.right + px(4), row.top, row.right - swatch.right - px(6), row.bottom - row.top);
        text(dc, &value, room, px(13), rgb(255, 255, 255), DT_CENTER);
        frame(dc, r, rgb(90, 90, 96));
    }
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16)
}

unsafe fn fill(dc: HDC, r: RECT, c: COLORREF) {
    let brush = CreateSolidBrush(c);
    FillRect(dc, &r, brush);
    let _ = DeleteObject(brush);
}

unsafe fn frame(dc: HDC, r: RECT, c: COLORREF) {
    let brush = CreateSolidBrush(c);
    FrameRect(dc, &r, brush);
    let _ = DeleteObject(brush);
}

unsafe fn round_box(dc: HDC, r: RECT, c: COLORREF, round: i32) {
    let brush = CreateSolidBrush(c);
    let old = SelectObject(dc, brush);
    let pen = SelectObject(dc, GetStockObject(NULL_PEN));
    let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, round, round);
    SelectObject(dc, pen);
    SelectObject(dc, old);
    let _ = DeleteObject(brush);
}

unsafe fn text(dc: HDC, s: &str, mut r: RECT, height: i32, c: COLORREF, align: DRAW_TEXT_FORMAT) {
    let font = CreateFontW(-height, 0, 0, 0, FW_SEMIBOLD.0 as i32, 0, 0, 0, DEFAULT_CHARSET.0.into(), OUT_DEFAULT_PRECIS.0.into(), CLIP_DEFAULT_PRECIS.0.into(), CLEARTYPE_QUALITY.0.into(), 0, w!("Segoe UI"));
    let old = SelectObject(dc, font);
    SetTextColor(dc, c);
    let mut units: Vec<u16> = s.encode_utf16().collect();
    DrawTextW(dc, &mut units, &mut r, align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(dc, old);
    let _ = DeleteObject(font);
}

thread_local! {
    /// The window procedure's picture, on the overlay's own thread.
    static SCENE: RefCell<Option<Scene>> = const { RefCell::new(None) };
}

/// The thread's whole work.
fn run(mode: Mode, shared: &Arc<Mutex<Shared>>) -> Outcome {
    let before = unsafe { GetForegroundWindow() };
    let Some(scene) = picture(mode) else {
        crate::pwarn!("screen tools: couldn't picture the screen");
        return Outcome::Failed;
    };
    let (x, y, w, h) = (scene.origin.0, scene.origin.1, scene.bright.w, scene.bright.h);
    SCENE.with(|s| *s.borrow_mut() = Some(scene));
    let shown = overlay(x, y, w, h, shared, before);
    let scene = SCENE.with(|s| s.borrow_mut().take());
    lock(shared).hwnd = 0;
    let Some(scene) = scene.filter(|_| shown) else { return Outcome::Failed };
    if lock(shared).cancel {
        return Outcome::Cancelled;
    }
    match (scene.mode, scene.chosen, scene.colour) {
        (Mode::Colour(format), _, Some(rgb)) => Outcome::Colour { rgb, format },
        (Mode::Text, Some(crop), _) => {
            let Scene { bright, dim, back, .. } = scene;
            drop((dim, back));
            read_text(bright.pixels(), bright.w as u32, crop)
        }
        _ => Outcome::Cancelled,
    }
}

/// Every monitor's picture, as it is now.
fn picture(mode: Mode) -> Option<Scene> {
    unsafe {
        let origin = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (w, h) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        let bright = Dib::new(w, h)?;
        let screen = GetDC(None);
        // CAPTUREBLT: layered windows are part of what's seen.
        let copied = BitBlt(bright.dc, 0, 0, w, h, screen, origin.0, origin.1, SRCCOPY | CAPTUREBLT);
        ReleaseDC(None, screen);
        copied.ok()?;
        let _ = GdiFlush();
        let mut pointer = POINT::default();
        let _ = GetCursorPos(&mut pointer);
        scene(mode, bright, origin, screens(origin), (pointer.x - origin.0, pointer.y - origin.1))
    }
}

/// The overlay's state over a picture already taken.
fn scene(mode: Mode, bright: Dib, origin: (i32, i32), screens: Vec<Screen>, pointer: (i32, i32)) -> Option<Scene> {
    let (w, h) = (bright.w, bright.h);
    let dim = match mode {
        Mode::Text => {
            let mut dim = Dib::new(w, h)?;
            for (to, from) in dim.pixels_mut().iter_mut().zip(bright.pixels()) {
                *to = (u32::from(*from) * DIM / 100) as u8;
            }
            Some(dim)
        }
        Mode::Colour(_) => None,
    };
    let back = Dib::new(w, h)?;
    Some(Scene { mode, bright, dim, back, origin, screens, pointer, from: None, pressed: false, chosen: None, colour: None })
}

fn screens(origin: (i32, i32)) -> Vec<Screen> {
    unsafe extern "system" fn each(monitor: HMONITOR, _dc: HDC, r: *mut RECT, data: LPARAM) -> windows::Win32::Foundation::BOOL {
        // SAFETY: `data` is the Vec below, alive for the whole enumeration.
        let list = &mut *(data.0 as *mut Vec<Screen>);
        let r = *r;
        let (mut dpi, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        list.push(Screen { at: Box4 { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top }, dpi });
        true.into()
    }
    let mut list: Vec<Screen> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut list as *mut _ as isize));
    }
    for s in &mut list {
        s.at.x -= origin.0;
        s.at.y -= origin.1;
    }
    list
}

/// The window over the screens, until it closes; false when it couldn't be made.
fn overlay(x: i32, y: i32, w: i32, h: i32, shared: &Arc<Mutex<Shared>>, before: HWND) -> bool {
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return false };
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: module.into(),
            hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        // Fails harmlessly the second time.
        RegisterClassExW(&class);
        let hwnd = match CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, CLASS, w!("Hihu screen tools"), WS_POPUP, x, y, w, h, None, None, module, None) {
            Ok(h) => h,
            Err(e) => {
                crate::pwarn!("screen tools: no window ({e})");
                return false;
            }
        };
        {
            let mut s = lock(shared);
            s.hwnd = hwnd.0 as isize;
            // Cancelled while the picture was taken.
            if s.cancel {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        // Or the shell takes it for a full-screen app and turns Do not disturb on.
        let _ = SetPropW(hwnd, NON_RUDE, HANDLE(1 as _));
        let _ = ShowWindow(hwnd, SW_SHOW);
        crate::settings_host::take_keyboard(hwnd);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            // The keyboard goes back while the overlay still holds it; taken
            // by someone else meanwhile, it stays theirs.
            if msg.message == WM_APP_CLOSE && msg.hwnd == hwnd {
                lock(shared).hwnd = 0;
                if GetForegroundWindow() == hwnd && !before.is_invalid() {
                    let _ = SetForegroundWindow(before);
                }
                let _ = DestroyWindow(hwnd);
                continue;
            }
            DispatchMessageW(&msg);
        }
        true
    }
}

/// The window property that keeps a window out of full-screen detection.
const NON_RUDE: PCWSTR = w!("NonRudeHWND");

/// Posted by the window to itself once it is finished with.
const WM_APP_CLOSE: u32 = WM_APP + 40;

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let close = || {
        let _ = PostMessageW(hwnd, WM_APP_CLOSE, WPARAM(0), LPARAM(0));
    };
    let at = || (i32::from(lp.0 as u16 as i16), i32::from((lp.0 >> 16) as u16 as i16));
    // Nothing that sends messages back here runs while the scene is borrowed.
    let with = |f: &mut dyn FnMut(&mut Scene)| {
        SCENE.with(|s| {
            if let Ok(mut s) = s.try_borrow_mut() {
                if let Some(s) = s.as_mut() {
                    f(s);
                }
            }
        })
    };
    // Change the scene and repaint what it left and what it came to.
    let change = |f: &mut dyn FnMut(&mut Scene)| {
        let mut dirty = Vec::new();
        with(&mut |s| {
            dirty = s.changing();
            f(s);
            dirty.extend(s.changing());
        });
        for r in dirty {
            let _ = InvalidateRect(hwnd, Some(&r), false);
        }
    };
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let r = ps.rcPaint;
            with(&mut |s| {
                s.compose(r);
                let _ = BitBlt(dc, r.left, r.top, r.right - r.left, r.bottom - r.top, s.back.dc, r.left, r.top, SRCCOPY);
            });
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEMOVE => {
            let p = at();
            change(&mut |s| s.pointer = p);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let p = at();
            SetCapture(hwnd);
            change(&mut |s| {
                s.pointer = p;
                s.pressed = true;
                if s.mode == Mode::Text {
                    s.from = Some(p);
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let p = at();
            let _ = ReleaseCapture();
            let mut done = false;
            change(&mut |s| {
                if !std::mem::take(&mut s.pressed) {
                    return;
                }
                s.pointer = p;
                match s.mode {
                    Mode::Text => {
                        s.chosen = s.selection();
                        done = s.chosen.is_some();
                        s.from = None;
                    }
                    Mode::Colour(_) => {
                        s.colour = s.bright.rgb(p.0, p.1);
                        done = s.colour.is_some();
                    }
                }
            });
            if done {
                close();
            }
            LRESULT(0)
        }
        // On release, so the click doesn't reach what's under the overlay.
        WM_RBUTTONUP => {
            close();
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let key = wp.0 as u16;
            if key == VK_ESCAPE.0 {
                close();
                return LRESULT(0);
            }
            let step = if GetKeyState(i32::from(VK_SHIFT.0)) < 0 { 10 } else { 1 };
            let by = match key {
                k if k == VK_LEFT.0 => (-step, 0),
                k if k == VK_RIGHT.0 => (step, 0),
                k if k == VK_UP.0 => (0, -step),
                k if k == VK_DOWN.0 => (0, step),
                _ => (0, 0),
            };
            let mut done = false;
            let mut moved = None;
            change(&mut |s| {
                if !matches!(s.mode, Mode::Colour(_)) {
                    return;
                }
                if key == VK_RETURN.0 {
                    s.colour = s.bright.rgb(s.pointer.0, s.pointer.1);
                    done = s.colour.is_some();
                } else if by != (0, 0) {
                    s.pointer = ((s.pointer.0 + by.0).clamp(0, s.bright.w - 1), (s.pointer.1 + by.1).clamp(0, s.bright.h - 1));
                    moved = Some((s.pointer.0 + s.origin.0, s.pointer.1 + s.origin.1));
                }
            });
            // Outside the borrow: it may send a mouse move here.
            if let Some((x, y)) = moved {
                let _ = SetCursorPos(x, y);
            }
            if done {
                close();
            }
            LRESULT(0)
        }
        // Alt on its own would open a menu that isn't there.
        WM_SYSCOMMAND if wp.0 & 0xFFF0 == SC_KEYMENU as usize => LRESULT(0),
        // Another window took over, or the screens changed under the picture.
        WM_ACTIVATE if wp.0 & 0xFFFF == WA_INACTIVE as usize => {
            close();
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            with(&mut |s| (s.chosen, s.colour) = (None, None));
            close();
            LRESULT(0)
        }
        // The picture is in pixels: Windows mustn't resize the window.
        WM_DPICHANGED => LRESULT(0),
        WM_CLOSE => {
            close();
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = RemovePropW(hwnd, NON_RUDE);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ---------------------------------------------------------------- reading

/// Copy the text in `crop` of a picture `stride` pixels wide, with Windows'
/// own reader.
fn read_text(pixels: &[u8], stride: u32, crop: Box4) -> Outcome {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    // WinRT's answers are waited for here, off the UI thread.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let outcome = recognize(pixels, stride, crop).unwrap_or_else(|e| {
        crate::pwarn!("screen tools: couldn't read text ({e})");
        Outcome::Failed
    });
    if com.is_ok() {
        unsafe { CoUninitialize() };
    }
    outcome
}

fn recognize(pixels: &[u8], stride: u32, crop: Box4) -> windows::core::Result<Outcome> {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    // The person's own languages, else any reader Windows has.
    let engine = match OcrEngine::TryCreateFromUserProfileLanguages() {
        Ok(e) => e,
        Err(_) => {
            let any = OcrEngine::AvailableRecognizerLanguages()?.into_iter().find_map(|l| OcrEngine::TryCreateFromLanguage(&l).ok());
            match any {
                Some(e) => e,
                None => return Ok(Outcome::NoReader),
            }
        }
    };
    let Some((image, w, h)) = ocr_picture(pixels, stride, crop, OcrEngine::MaxImageDimension()?) else { return Ok(Outcome::Failed) };
    let writer = DataWriter::new()?;
    writer.WriteBytes(&image)?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&writer.DetachBuffer()?, BitmapPixelFormat::Bgra8, w as i32, h as i32)?;
    let tight = spaceless(&engine.RecognizerLanguage()?.LanguageTag()?.to_string());
    let mut lines = Vec::new();
    for line in engine.RecognizeAsync(&bitmap)?.get()?.Lines()? {
        let words: Vec<String> = line.Words()?.into_iter().filter_map(|w| w.Text().ok()).map(|t| t.to_string()).collect();
        lines.push(join_words(words.iter().map(String::as_str), tight));
    }
    lines.retain(|l| !l.trim().is_empty());
    Ok(if lines.is_empty() { Outcome::NoText } else { Outcome::Text(lines.join("\r\n")) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    /// A white picture with black lines of text on it, drawn by GDI.
    fn page(w: i32, h: i32, lines: &[&str]) -> Dib {
        let page = Dib::new(w, h).unwrap();
        unsafe {
            fill(page.dc, rect(0, 0, w, h), rgb(255, 255, 255));
            SetBkMode(page.dc, TRANSPARENT);
            for (i, line) in lines.iter().enumerate() {
                text(page.dc, line, rect(20, 20 + i as i32 * 36, w - 40, 30), 18, rgb(0, 0, 0), DT_LEFT);
            }
            let _ = GdiFlush();
        }
        page
    }

    #[test]
    fn windows_reads_text_off_a_picture() {
        let page = page(420, 120, &["The quick brown fox", "jumps over 42 dogs"]);
        match read_text(page.pixels(), 420, Box4 { x: 0, y: 0, w: 420, h: 120 }) {
            Outcome::NoReader => eprintln!("skipped: Windows has no text reader here"),
            Outcome::Text(t) => {
                let t = t.to_lowercase();
                assert!(t.contains("quick brown") && t.contains("42") && t.contains("\r\n"), "read: {t:?}");
            }
            _ => panic!("nothing was read"),
        }
        let blank = page_blank();
        assert!(matches!(read_text(blank.pixels(), 100, Box4 { x: 0, y: 0, w: 100, h: 40 }), Outcome::NoText | Outcome::NoReader));
    }

    fn page_blank() -> Dib {
        page(100, 40, &[])
    }

    /// The overlay's two looks drawn into memory, no window:
    /// `HIHU_SNIP_PICTURES=<dir> cargo test ... -- --ignored snip_pictures`.
    #[test]
    #[ignore]
    fn snip_pictures() {
        let Some(dir) = std::env::var_os("HIHU_SNIP_PICTURES") else { return };
        let dir = std::path::PathBuf::from(dir);
        let (w, h) = (900, 500);
        let screens = |dpi| vec![Screen { at: Box4 { x: 0, y: 0, w, h }, dpi }];
        let lines = ["Invoice 2041 is due on Friday", "Send it to the finance team", "before noon, please."];
        let paint = |mode, dpi: u32, pointer, from: Option<(i32, i32)>, name: &str| {
            let mut picture = page(w, h, &lines);
            // A patch of colour to pick from.
            unsafe { fill(picture.dc, rect(500, 260, 200, 140), rgb(31, 111, 235)) };
            unsafe { let _ = GdiFlush(); }
            picture.pixels_mut().iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
            let mut s = scene(mode, picture, (0, 0), screens(dpi), pointer).unwrap();
            s.from = from;
            s.compose(rect(0, 0, w, h));
            unsafe { let _ = GdiFlush(); }
            let mut out = s.back.pixels().to_vec();
            out.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
            crate::services::imaging::save_png(&dir.join(name), w as u32, h as u32, &out).unwrap();
        };
        paint(Mode::Text, 96, (300, 300), None, "snip-text.png");
        paint(Mode::Text, 96, (340, 100), Some((15, 15)), "snip-drag.png");
        paint(Mode::Colour(ColourFormat::Hex), 96, (502, 262), None, "snip-colour.png");
        paint(Mode::Colour(ColourFormat::Rgb), 144, (880, 480), None, "snip-colour-150.png");
    }

    /// The real window over the real screen for a moment, driven by posted
    /// messages: `cargo test ... -- --ignored the_overlay_comes_and_goes`.
    #[test]
    #[ignore]
    fn the_overlay_comes_and_goes() {
        let lp = |x: i32, y: i32| LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
        let run = |mode, send: &dyn Fn(HWND)| {
            let (tx, rx) = mpsc::channel();
            let snip = Snip::start(mode, move |o| tx.send(o).unwrap()).unwrap();
            for _ in 0..200 {
                if snip.open() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let hwnd = HWND(lock(&snip.shared).hwnd as *mut _);
            assert!(!hwnd.is_invalid(), "no window");
            std::thread::sleep(Duration::from_millis(100));
            send(hwnd);
            let out = rx.recv_timeout(Duration::from_secs(10)).expect("no answer");
            assert!(!snip.open());
            assert!(!unsafe { IsWindow(hwnd) }.as_bool(), "window left behind");
            out
        };
        let post = |h: HWND, m, w, l| unsafe { PostMessageW(h, m, WPARAM(w), l).unwrap() };
        let colour = run(Mode::Colour(ColourFormat::Hex), &|h| {
            post(h, WM_MOUSEMOVE, 0, lp(40, 40));
            post(h, WM_KEYDOWN, VK_RETURN.0 as usize, LPARAM(0));
        });
        assert!(matches!(colour, Outcome::Colour { .. }));
        let clicked = run(Mode::Colour(ColourFormat::Rgb), &|h| {
            post(h, WM_LBUTTONDOWN, 0, lp(60, 60));
            post(h, WM_LBUTTONUP, 0, lp(60, 60));
        });
        assert!(matches!(clicked, Outcome::Colour { .. }));
        let dragged = run(Mode::Text, &|h| {
            post(h, WM_LBUTTONDOWN, 0, lp(0, 0));
            post(h, WM_MOUSEMOVE, 0, lp(300, 120));
            post(h, WM_LBUTTONUP, 0, lp(300, 120));
        });
        assert!(matches!(dragged, Outcome::Text(_) | Outcome::NoText | Outcome::NoReader));
        let escaped = run(Mode::Text, &|h| post(h, WM_KEYDOWN, VK_ESCAPE.0 as usize, LPARAM(0)));
        assert!(matches!(escaped, Outcome::Cancelled));
        let right = run(Mode::Colour(ColourFormat::Hex), &|h| post(h, WM_RBUTTONUP, 0, lp(5, 5)));
        assert!(matches!(right, Outcome::Cancelled));
        // Cancelled by a second press of the shortcut, even before the window.
        let (tx, rx) = mpsc::channel();
        Snip::start(Mode::Text, move |o| tx.send(o).unwrap()).unwrap().cancel();
        assert!(matches!(rx.recv_timeout(Duration::from_secs(10)), Ok(Outcome::Cancelled)));
    }
}
