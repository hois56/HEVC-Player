#![allow(unsafe_op_in_unsafe_fn)]
use crate::media::Picture;
use std::{
    cell::RefCell,
    collections::VecDeque,
    ffi::OsString,
    mem::{size_of, zeroed},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::*,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::Dialogs::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*,
        WindowsAndMessaging::*,
    },
};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self {
            x,
            y,
            w: w.max(0),
            h: h.max(0),
        }
    }
    pub fn has(self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    fn native(self) -> RECT {
        RECT {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }
}
#[derive(Clone)]
pub enum Event {
    Paint,
    Resize,
    Tick,
    Close,
    Open(PathBuf),
    Down(i32, i32),
    Up(i32, i32),
    Move(i32, i32),
    Double(i32, i32),
    Wheel(i32, i32, i32, bool),
    Key(u32, bool, bool),
    Text(u16),
}
thread_local! {static QUEUE:RefCell<VecDeque<Event>>=RefCell::new(VecDeque::new());}
fn event(e: Event) {
    QUEUE.with_borrow_mut(|q| q.push_back(e));
}
pub fn events() -> Vec<Event> {
    QUEUE.with_borrow_mut(|q| q.drain(..).collect())
}
const WORK_READY: u32 = WM_APP + 1;
pub fn wake_for_media(hwnd: usize) {
    unsafe {
        PostMessageW(hwnd as HWND, WORK_READY, 0, 0);
    }
}
pub fn ctrl() -> bool {
    unsafe { GetKeyState(VK_CONTROL as _) < 0 }
}
fn shift() -> bool {
    unsafe { GetKeyState(VK_SHIFT as _) < 0 }
}
unsafe extern "system" fn wnd(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps = zeroed();
            BeginPaint(hwnd, &mut ps);
            EndPaint(hwnd, &ps);
            event(Event::Paint);
        }
        WM_SIZE => event(Event::Resize),
        WM_TIMER | WORK_READY => event(Event::Tick),
        WM_CLOSE => event(Event::Close),
        WM_LBUTTONDOWN => {
            SetFocus(hwnd);
            SetCapture(hwnd);
            event(Event::Down(x, y));
        }
        WM_LBUTTONDBLCLK => {
            SetCapture(hwnd);
            event(Event::Double(x, y));
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            event(Event::Up(x, y));
        }
        WM_MOUSEMOVE => event(Event::Move(x, y)),
        WM_MOUSEWHEEL => {
            let mut p = POINT { x, y };
            ScreenToClient(hwnd, &mut p);
            const MK_CONTROL: usize = 0x0008;
            let control = (wp & MK_CONTROL) != 0 || ctrl();
            event(Event::Wheel(p.x, p.y, (wp >> 16) as i16 as i32, control));
        }
        WM_KEYDOWN if wp == VK_SPACE as usize && lp & (1 << 30) != 0 => {}
        WM_KEYDOWN => event(Event::Key(wp as u32, ctrl(), shift())),
        WM_CHAR => event(Event::Text(wp as u16)),
        WM_DROPFILES => {
            let drop = wp as HDROP;
            let count = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
            if count > 0 {
                let n = DragQueryFileW(drop, count - 1, null_mut(), 0);
                let mut buf = vec![0; n as usize + 1];
                DragQueryFileW(drop, count - 1, buf.as_mut_ptr(), n + 1);
                event(Event::Open(OsString::from_wide(&buf[..n as usize]).into()));
            }
            DragFinish(drop);
        }
        WM_GETMINMAXINFO => {
            let info = &mut *(lp as *mut MINMAXINFO);
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            info.ptMinTrackSize = POINT {
                x: 720 * dpi / 96,
                y: 460 * dpi / 96,
            };
        }
        WM_DPICHANGED => {
            let r = &*(lp as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            event(Event::Resize);
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    };
    0
}
pub struct Window {
    pub hwnd: HWND,
    pub video_host: HWND,
    pub video: HWND,
    pub dpi: i32,
    old: WINDOWPLACEMENT,
    last_host: Option<(Rect, bool, i32)>,
    last_video: Option<(Rect, bool, i32)>,
    timer_ms: u32,
    gdiplus: usize,
    ui_fonts: [HANDLE; 2],
}
impl Window {
    pub unsafe fn create() -> Result<Self, String> {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let inst = GetModuleHandleW(null());
        let class = wide("HEVCPlayer.Main");
        let title = wide("HEVC 플레이어");
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wnd),
            hInstance: inst,
            hIcon: LoadIconW(inst, 101usize as *const u16),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let dpi = GetDpiForSystem() as i32;
        let mut work: RECT = zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut _ as _, 0);
        let w = (1060 * dpi / 96).min(work.right - work.left);
        let h = (740 * dpi / 96).min(work.bottom - work.top);
        let hwnd = CreateWindowExW(
            WS_EX_ACCEPTFILES,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            work.left + (work.right - work.left - w) / 2,
            work.top + (work.bottom - work.top - h) / 2,
            w,
            h,
            null_mut(),
            null_mut(),
            inst,
            null(),
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        use windows_sys::Win32::Graphics::Dwm::{
            DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
        };
        let dark = 1i32;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark as *const i32).cast(),
            4,
        );
        // SS_BLACKRECT uses the theme's dark shadow (often #696969). Paint the
        // exposed margin ourselves and never erase VLC's Direct3D child.
        let video_class = wide("HEVCPlayer.Video");
        let video_wc = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: inst,
            hbrBackground: GetStockObject(BLACK_BRUSH),
            lpszClassName: video_class.as_ptr(),
            ..zeroed()
        };
        if RegisterClassW(&video_wc) == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let video_host = CreateWindowExW(
            0,
            video_class.as_ptr(),
            null(),
            WS_CHILD | WS_DISABLED | WS_CLIPCHILDREN,
            0,
            0,
            1,
            1,
            hwnd,
            null_mut(),
            inst,
            null(),
        );
        if video_host.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let video = CreateWindowExW(
            0,
            video_class.as_ptr(),
            null(),
            WS_CHILD | WS_DISABLED | WS_CLIPCHILDREN,
            0,
            0,
            1,
            1,
            video_host,
            null_mut(),
            inst,
            null(),
        );
        if video.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        DragAcceptFiles(hwnd, 1);
        SetTimer(hwnd, 1, 15, None);
        let mut old: WINDOWPLACEMENT = zeroed();
        old.length = size_of::<WINDOWPLACEMENT>() as u32;
        Ok(Self {
            hwnd,
            video_host,
            video,
            dpi,
            old,
            last_host: None,
            last_video: None,
            timer_ms: 15,
            gdiplus: 0,
            ui_fonts: [null_mut(); 2],
        })
    }
    // Run font registration concurrently with loading the decoder.
    pub unsafe fn prepare_graphics(&mut self) {
        use windows_sys::Win32::Graphics::GdiPlus as gp;
        let input = gp::GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        gp::GdiplusStartup(&mut self.gdiplus, &input, null_mut());
        self.ui_fonts = [
            include_bytes!("../assets/fonts/Pretendard-Regular.otf").as_slice(),
            include_bytes!("../assets/fonts/Pretendard-SemiBold.otf").as_slice(),
        ]
        .map(|bytes| {
            let mut count = 0;
            AddFontMemResourceEx(
                bytes.as_ptr().cast(),
                bytes.len() as u32,
                null(),
                &raw mut count,
            )
        });
    }
    pub fn update_notice(&self, version: &str) {
        let title = wide(&format!(
            "HEVC 플레이어   ·   새 버전 {version} 준비 완료  —  종료 시 자동 설치"
        ));
        unsafe {
            SetWindowTextW(self.hwnd, title.as_ptr());
        }
    }
    pub fn show(&self) {
        unsafe {
            ShowWindow(self.hwnd, SW_SHOW);
            UpdateWindow(self.hwnd);
        }
    }
    pub fn size(&mut self) -> (i32, i32) {
        unsafe {
            self.dpi = GetDpiForWindow(self.hwnd) as i32;
            let mut r = zeroed();
            GetClientRect(self.hwnd, &mut r);
            (self.logical(r.right), self.logical(r.bottom))
        }
    }
    pub fn logical(&self, px: i32) -> i32 {
        (px as f64 * 96. / self.dpi.max(1) as f64).round() as i32
    }
    pub fn playback_timer(&mut self, ms: u32) {
        if ms != self.timer_ms {
            unsafe {
                SetTimer(self.hwnd, 1, ms, None);
            }
            self.timer_ms = ms;
        }
    }
    pub fn place(
        &mut self,
        r: Rect,
        viewport: Rect,
        visible: bool,
        covered: i32,
        keep_live: bool,
    ) {
        // Clip the zoomed video surface using a fixed viewport parent window so
        // zoom/pan updates are a single atomic SetWindowPos without SetWindowRgn
        // mismatches or one-frame distortion.
        let mut host = Rect::new(
            viewport.x,
            viewport.y,
            viewport.w,
            (viewport.h - covered).max(0),
        );
        if keep_live && !visible {
            host.y = -host.h - 1;
        }
        let show = visible || keep_live;
        let child = Rect::new(r.x - viewport.x, r.y - viewport.y, r.w, r.h);
        let px = |n: i32| (n as f64 * self.dpi as f64 / 96.).round() as i32;
        if self.last_host != Some((host, show, self.dpi)) {
            self.last_host = Some((host, show, self.dpi));
            let hx = px(host.x);
            let hy = px(host.y);
            let hw = (px(host.x + host.w) - hx).max(1);
            let hh = (px(host.y + host.h) - hy).max(1);
            unsafe {
                SetWindowPos(
                    self.video_host,
                    null_mut(),
                    hx,
                    hy,
                    hw,
                    hh,
                    SWP_NOZORDER
                        | SWP_NOACTIVATE
                        | if show {
                            SWP_SHOWWINDOW
                        } else {
                            SWP_HIDEWINDOW
                        },
                );
            }
        }
        if self.last_video != Some((child, show, self.dpi)) {
            self.last_video = Some((child, show, self.dpi));
            let vx = px(child.x);
            let vy = px(child.y);
            let vw = (px(child.x + child.w) - vx).max(1);
            let vh = (px(child.y + child.h) - vy).max(1);
            unsafe {
                SetWindowPos(
                    self.video,
                    null_mut(),
                    vx,
                    vy,
                    vw,
                    vh,
                    SWP_NOZORDER
                        | SWP_NOACTIVATE
                        | SWP_NOCOPYBITS
                        | if show {
                            SWP_SHOWWINDOW
                        } else {
                            SWP_HIDEWINDOW
                        },
                );
                if show {
                    InvalidateRect(self.video, null(), 1);
                }
            }
        }
    }
    pub fn fullscreen(&mut self, on: bool) {
        unsafe {
            if on {
                GetWindowPlacement(self.hwnd, &mut self.old);
                let mut m: MONITORINFO = zeroed();
                m.cbSize = size_of::<MONITORINFO>() as _;
                GetMonitorInfoW(
                    MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST),
                    &mut m,
                );
                let r = m.rcMonitor;
                SetWindowLongPtrW(
                    self.hwnd,
                    GWL_STYLE,
                    (WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN) as isize,
                );
                SetWindowPos(
                    self.hwnd,
                    HWND_TOP,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_FRAMECHANGED,
                );
            } else {
                SetWindowLongPtrW(
                    self.hwnd,
                    GWL_STYLE,
                    (WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN) as isize,
                );
                SetWindowPlacement(self.hwnd, &self.old);
                SetWindowPos(
                    self.hwnd,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
                );
            }
        }
    }
    pub fn screen_cursor() -> Option<(i32, i32)> {
        unsafe {
            let mut p = zeroed();
            (GetCursorPos(&mut p) != 0).then_some((p.x, p.y))
        }
    }
    pub fn dialog(&self, save: bool) -> Option<PathBuf> {
        unsafe {
            let ext: Vec<String> =
                serde_json::from_str(include_str!("../media-formats.json")).unwrap();
            let mask = ext
                .iter()
                .map(|e| format!("*{e}"))
                .collect::<Vec<_>>()
                .join(";");
            let filter = wide(&if save {
                "MP4 동영상\0*.mp4\0".into()
            } else {
                format!("동영상\0{mask}\0모든 파일\0*.*\0")
            });
            let mut buf = vec![0u16; 32768];
            let ext = wide("mp4");
            let mut ofn: OPENFILENAMEW = zeroed();
            ofn.lStructSize = size_of::<OPENFILENAMEW>() as _;
            ofn.hwndOwner = self.hwnd;
            ofn.lpstrFile = buf.as_mut_ptr();
            ofn.nMaxFile = buf.len() as _;
            ofn.lpstrFilter = filter.as_ptr();
            ofn.lpstrDefExt = ext.as_ptr();
            ofn.Flags = OFN_EXPLORER
                | OFN_NOCHANGEDIR
                | OFN_PATHMUSTEXIST
                | if save {
                    OFN_OVERWRITEPROMPT
                } else {
                    OFN_FILEMUSTEXIST
                };
            let ok = if save {
                GetSaveFileNameW(&mut ofn)
            } else {
                GetOpenFileNameW(&mut ofn)
            };
            if ok == 0 {
                return None;
            }
            Some(OsString::from_wide(&buf[..buf.iter().position(|n| *n == 0)?]).into())
        }
    }
}
pub fn message(hwnd: HWND, text: &str) {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(text).as_ptr(),
            wide("HEVC 플레이어").as_ptr(),
            MB_OK,
        );
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        for font in self.ui_fonts {
            if !font.is_null() {
                unsafe {
                    RemoveFontMemResourceEx(font);
                }
            }
        }
        if self.gdiplus != 0 {
            unsafe {
                windows_sys::Win32::Graphics::GdiPlus::GdiplusShutdown(self.gdiplus);
            }
        }
    }
}
pub struct Canvas {
    hwnd: HWND,
    dpi: i32,
    dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    fonts: [HFONT; 7],
    old_font: HGDIOBJ,
    px: i32,
    py: i32,
}
fn color(rgb: u32) -> u32 {
    (rgb & 255) << 16 | (rgb & 0xff00) | rgb >> 16
}
#[derive(Clone, Copy)]
pub enum Face {
    Body,
    Button,
    Heading,
    Caption,
    Time,
    Title,
    Icon,
}
impl Canvas {
    pub unsafe fn new(win: &Window) -> Self {
        let hwnd = win.hwnd;
        let screen = GetDC(hwnd);
        let dc = CreateCompatibleDC(screen);
        let mut r = zeroed();
        GetClientRect(hwnd, &mut r);
        let bitmap = CreateCompatibleBitmap(screen, r.right.max(1), r.bottom.max(1));
        let old_bitmap = SelectObject(dc, bitmap);
        SetMapMode(dc, MM_ANISOTROPIC);
        SetWindowExtEx(dc, 96, 96, null_mut());
        SetViewportExtEx(dc, win.dpi, win.dpi, null_mut());
        let body = if win.ui_fonts[0].is_null() {
            "Malgun Gothic"
        } else {
            "Pretendard"
        };
        let semibold = if win.ui_fonts[1].is_null() {
            "Malgun Gothic"
        } else {
            "Pretendard SemiBold"
        };
        let fonts = [
            (body, 15, 400),
            (semibold, 15, 600),
            (semibold, 16, 600),
            (body, 13, 400),
            ("Consolas", 14, 400),
            (semibold, 25, 600),
            ("Segoe MDL2 Assets", 16, 400),
        ]
        .map(|(family, height, weight)| {
            CreateFontW(
                -height,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as _,
                0,
                0,
                CLEARTYPE_QUALITY as _,
                0,
                wide(family).as_ptr(),
            )
        });
        let old_font = SelectObject(dc, fonts[0]);
        SetBkMode(dc, TRANSPARENT as _);
        ReleaseDC(hwnd, screen);
        Self {
            hwnd,
            dpi: win.dpi,
            dc,
            bitmap,
            old_bitmap,
            fonts,
            old_font,
            px: r.right,
            py: r.bottom,
        }
    }
    pub fn fits(&self, win: &Window) -> bool {
        unsafe {
            let mut r = zeroed();
            GetClientRect(win.hwnd, &mut r);
            self.dpi == win.dpi && self.px == r.right && self.py == r.bottom
        }
    }
    pub fn present(&self) {
        unsafe {
            let screen = GetDC(self.hwnd);
            let saved = SaveDC(self.dc);
            SetMapMode(self.dc, MM_TEXT);
            BitBlt(screen, 0, 0, self.px, self.py, self.dc, 0, 0, SRCCOPY);
            RestoreDC(self.dc, saved);
            ReleaseDC(self.hwnd, screen);
        }
    }
    pub fn fill(&self, r: Rect, rgb: u32) {
        unsafe {
            let brush = GetStockObject(DC_BRUSH);
            SetDCBrushColor(self.dc, color(rgb));
            FillRect(self.dc, &r.native(), brush);
        }
    }
    pub fn play_button(&self, rect: Rect, playing: bool, bg: u32, ink: u32) -> bool {
        use windows_sys::Win32::Graphics::GdiPlus as gp;
        unsafe {
            let saved = SaveDC(self.dc);
            SetMapMode(self.dc, MM_TEXT);
            let mut g = null_mut();
            let mut brush = null_mut();
            let ready = gp::GdipCreateFromHDC(self.dc, &mut g) == gp::Ok
                && gp::GdipCreateSolidFill(bg | 0xff000000, &mut brush) == gp::Ok;
            if ready {
                gp::GdipSetPageUnit(g, gp::UnitPixel);
                gp::GdipSetSmoothingMode(g, gp::SmoothingModeAntiAlias8x8);
                gp::GdipSetPixelOffsetMode(g, gp::PixelOffsetModeHalf);
                let scale = self.dpi as f32 / 96.;
                let d = rect.w.min(rect.h) as f32 * scale;
                let x = (rect.x as f32 + rect.w as f32 * 0.5) * scale;
                let y = (rect.y as f32 + rect.h as f32 * 0.5) * scale;
                gp::GdipFillEllipse(g, brush.cast(), x - d * 0.5, y - d * 0.5, d, d);
                gp::GdipSetSolidFillColor(brush, ink | 0xff000000);
                if playing {
                    for offset in [-0.15, 0.04] {
                        gp::GdipFillRectangle(
                            g,
                            brush.cast(),
                            x + offset * d,
                            y - 0.19 * d,
                            0.11 * d,
                            0.38 * d,
                        );
                    }
                } else {
                    let points =
                        [(-0.12, -0.21), (0.23, 0.), (-0.12, 0.21)].map(|(dx, dy)| gp::PointF {
                            X: x + dx * d,
                            Y: y + dy * d,
                        });
                    gp::GdipFillPolygon(g, brush.cast(), points.as_ptr(), 3, gp::FillModeAlternate);
                }
            }
            if !brush.is_null() {
                gp::GdipDeleteBrush(brush.cast());
            }
            if !g.is_null() {
                gp::GdipDeleteGraphics(g);
            }
            RestoreDC(self.dc, saved);
            ready
        }
    }
    pub fn round(&self, r: Rect, radius: i32, rgb: u32) {
        if r.w == 0 || r.h == 0 {
            return;
        }
        unsafe {
            let old_pen = SelectObject(self.dc, GetStockObject(NULL_PEN));
            let old_brush = SelectObject(self.dc, GetStockObject(DC_BRUSH));
            SetDCBrushColor(self.dc, color(rgb));
            RoundRect(
                self.dc,
                r.x,
                r.y,
                r.x + r.w + 1,
                r.y + r.h + 1,
                radius * 2,
                radius * 2,
            );
            SelectObject(self.dc, old_brush);
            SelectObject(self.dc, old_pen);
        }
    }
    pub fn polygon(&self, vertices: &[(i32, i32)], rgb: u32) {
        let p: Vec<_> = vertices.iter().map(|&(x, y)| POINT { x, y }).collect();
        unsafe {
            let pen = SelectObject(self.dc, GetStockObject(NULL_PEN));
            let brush = SelectObject(self.dc, GetStockObject(DC_BRUSH));
            SetDCBrushColor(self.dc, color(rgb));
            Polygon(self.dc, p.as_ptr(), p.len() as i32);
            SelectObject(self.dc, brush);
            SelectObject(self.dc, pen);
        }
    }
    pub fn text(&self, r: Rect, s: &str, rgb: u32, center: bool) {
        self.label(r, s, rgb, center, Face::Body);
    }
    pub fn text_width(&self, s: &str, face: Face) -> i32 {
        unsafe {
            SelectObject(self.dc, self.fonts[face as usize]);
            let text = wide(s);
            let mut size = SIZE::default();
            GetTextExtentPoint32W(self.dc, text.as_ptr(), (text.len() - 1) as i32, &mut size);
            size.cx
        }
    }
    pub fn label(&self, r: Rect, s: &str, rgb: u32, center: bool, face: Face) {
        unsafe {
            SelectObject(self.dc, self.fonts[face as usize]);
            SetTextColor(self.dc, color(rgb));
            let s = wide(s);
            DrawTextW(
                self.dc,
                s.as_ptr(),
                -1,
                &mut r.native(),
                DT_SINGLELINE
                    | DT_VCENTER
                    | DT_END_ELLIPSIS
                    | DT_NOPREFIX
                    | if center { DT_CENTER } else { DT_LEFT },
            );
        }
    }
    pub fn picture(&self, r: Rect, p: &Picture) {
        unsafe {
            let mut b: BITMAPINFO = zeroed();
            b.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as _;
            b.bmiHeader.biWidth = p.w;
            b.bmiHeader.biHeight = -p.h;
            b.bmiHeader.biPlanes = 1;
            b.bmiHeader.biBitCount = 32;
            SetStretchBltMode(self.dc, HALFTONE);
            SetBrushOrgEx(self.dc, 0, 0, null_mut());
            StretchDIBits(
                self.dc,
                r.x,
                r.y,
                r.w,
                r.h,
                0,
                0,
                p.w,
                p.h,
                p.bytes.as_ptr() as _,
                &b,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }
    #[cfg(test)]
    pub fn sampled_pixels(&self, r: Rect) -> Vec<u32> {
        (1..8)
            .flat_map(|y| {
                (1..8).map(move |x| unsafe {
                    GetPixel(self.dc, r.x + r.w * x / 8, r.y + r.h * y / 8)
                })
            })
            .collect()
    }
    pub fn clip(&self, r: Rect) {
        unsafe {
            SaveDC(self.dc);
            IntersectClipRect(self.dc, r.x, r.y, r.x + r.w, r.y + r.h);
        }
    }
    pub fn unclip(&self) {
        unsafe {
            RestoreDC(self.dc, -1);
        }
    }
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old_font);
            for font in self.fonts {
                DeleteObject(font);
            }
            SelectObject(self.dc, self.old_bitmap);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
pub fn pump() -> bool {
    unsafe {
        let mut msg = zeroed();
        if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
            return false;
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
        true
    }
}

#[cfg(test)]
pub(super) fn check_transport_at_display_scales(win: &mut Window) {
    let original_dpi = win.dpi;
    let (background, mint, ink) = (0x1a2023, 0x8fe4c1, 0x112b24);
    for dpi in [96, 120, 144, 192] {
        win.dpi = dpi;
        let c = unsafe { Canvas::new(win) };
        for (face, text, width, height) in [
            (Face::Body, "파일", 50, 28),
            (Face::Heading, "파일 선택", 116 - 31, 35),
            (Face::Heading, "내보내기", 123 - 31, 32),
            (Face::Button, "타임라인에 추가", 130 - 31, 29),
            (Face::Button, "복제", 64 - 31, 30),
        ] {
            assert!(
                c.text_width(text, face) <= width,
                "{text} clipped at {dpi} DPI"
            );
            unsafe {
                let mut name = [0; 64];
                GetTextFaceW(c.dc, name.len() as i32, name.as_mut_ptr());
                let name =
                    String::from_utf16_lossy(&name[..name.iter().position(|&ch| ch == 0).unwrap()]);
                assert!(
                    name.starts_with("Pretendard") || name.starts_with("프리텐다드"),
                    "unexpected UI font {name}"
                );
                let mut metrics: TEXTMETRICW = zeroed();
                assert_ne!(GetTextMetricsW(c.dc, &mut metrics), 0);
                assert_eq!(
                    metrics.tmWeight,
                    if matches!(face, Face::Body) { 400 } else { 600 }
                );
                assert!(metrics.tmHeight <= height, "{text} too tall at {dpi} DPI");
                let chars = wide(text);
                let mut glyphs = vec![0; chars.len() - 1];
                let count = GetGlyphIndicesW(
                    c.dc,
                    chars.as_ptr(),
                    glyphs.len() as i32,
                    glyphs.as_mut_ptr(),
                    GGI_MARK_NONEXISTING_GLYPHS,
                );
                assert_eq!(count as usize, glyphs.len());
                assert!(!glyphs.contains(&0xffff), "missing glyph in {text}");
            }
        }
        for playing in [false, true] {
            c.fill(Rect::new(0, 0, 48, 48), background);
            assert!(c.play_button(Rect::new(4, 4, 32, 32), playing, mint, ink));
            unsafe {
                let saved = SaveDC(c.dc);
                SetMapMode(c.dc, MM_TEXT);
                let diameter = 32 * dpi / 96;
                let center = 20 * dpi / 96;
                let mut blended = 0;
                for y in 0..2 * center {
                    for x in 0..2 * center {
                        let radius = ((x - center) as f64).hypot((y - center) as f64);
                        if (radius - diameter as f64 / 2.).abs() < 2. {
                            let rgb = GetPixel(c.dc, x, y);
                            if rgb != color(mint) && rgb != color(background) {
                                blended += 1;
                            }
                        }
                    }
                }
                assert!(blended > diameter, "jagged circle at {dpi} DPI");
                assert_eq!(
                    GetPixel(c.dc, center, center),
                    color(if playing { mint } else { ink })
                );
                RestoreDC(c.dc, saved);
            }
        }
    }
    win.dpi = original_dpi;
}
