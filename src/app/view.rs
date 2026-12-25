use super::*;

const STAGE: u32 = 0x101416;
const CHROME: u32 = 0x1a2023;
const PANEL: u32 = 0x20272a;
const SURFACE: u32 = 0x30393d;
const LINE: u32 = 0x394247;
const INK: u32 = 0xf0f4f3;
const MUTED: u32 = 0xa3afaf;
const DIM: u32 = 0x829091;
const MINT: u32 = 0x8fe4c1;
const DEEP: u32 = 0x112b24;
pub(super) const FOOT: i32 = 58;
fn r(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect::new(x, y, w, h)
}

#[derive(Clone, Copy, PartialEq)]
enum Button {
    Plain,
    Raised,
    Primary,
    Field,
}
fn glyph(a: Act, playing: bool, editing: bool, muted: bool) -> &'static str {
    match a {
        Act::Open => "\u{e8b7}",
        Act::Edit if editing => "\u{e72b}",
        Act::Edit => "\u{e70f}",
        Act::Play if playing => "\u{e769}",
        Act::Play => "\u{e768}",
        Act::Prev => "\u{e892}",
        Act::Next => "\u{e893}",
        Act::Back => "\u{e100}",
        Act::Forward => "\u{e101}",
        Act::Full => "\u{e740}",
        Act::Help => "\u{e897}",
        Act::Dup => "\u{e8c8}",
        Act::Split => "\u{e8c6}",
        Act::Del => "\u{e74d}",
        Act::Undo => "\u{e7a7}",
        Act::Redo => "\u{e7a6}",
        Act::Inspector => "\u{e90f}",
        Act::Plus | Act::Add => "\u{e710}",
        Act::Minus => "\u{e738}",
        Act::Fit => "\u{e9a6}",
        Act::Volume if muted => "\u{e74f}",
        Act::Volume => "\u{e767}",
        Act::Export => "\u{e898}",
        _ => "",
    }
}
fn short_time(t: i64) -> String {
    let s = t.max(0) / SECOND;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}
impl App {
    pub(super) fn enabled(&self, a: Act) -> bool {
        if self.export.is_some() {
            return a == Act::Export;
        }
        match a {
            Act::Undo => self.ready() && self.timeline.can_undo(),
            Act::Redo => self.ready() && self.timeline.can_redo(),
            Act::Split => self.ready() && self.split_point().is_some(),
            Act::Start | Act::End | Act::Del | Act::Dup | Act::Prev | Act::Next | Act::Export => {
                self.ready() && self.timeline.clip().is_some()
            }
            Act::Add => self.ready(),
            Act::Edit | Act::Back | Act::Forward => self.path.is_some(),
            _ => true,
        }
    }
    fn button(&mut self, c: &Canvas, rect: Rect, a: Act, label: &str, style: Button) {
        let input = self.typing.as_ref().filter(|i| i.field == a);
        let enabled = self.enabled(a);
        let hot = enabled && self.hover == Some(a);
        let icon = glyph(a, self.playing, self.edit, self.volume == 0);
        let active = a == Act::Inspector && self.inspector;
        let bg = match style {
            Button::Primary => Some(if !enabled {
                SURFACE
            } else if hot {
                0xaaf5d5
            } else {
                MINT
            }),
            Button::Field => Some(if hot { 0x303a3e } else { STAGE }),
            Button::Raised => Some(if hot { 0x455156 } else { SURFACE }),
            Button::Plain if active => Some(0x283f37),
            Button::Plain if hot => Some(SURFACE),
            Button::Plain => None,
        };
        if let Some(bg) = bg {
            if a == Act::Play
                && c.play_button(rect, self.playing, bg, if enabled { DEEP } else { DIM })
            {
                self.hits.push((rect, a));
                return;
            }
            let radius = if a == Act::Play { rect.h / 2 } else { 6 };
            c.round(
                rect,
                radius,
                if input.is_some() {
                    MINT
                } else if style == Button::Field {
                    LINE
                } else {
                    bg
                },
            );
            if input.is_some() || style == Button::Field {
                c.round(
                    r(rect.x + 1, rect.y + 1, rect.w - 2, rect.h - 2),
                    radius - 1,
                    bg,
                );
            }
        }
        let ink = if !enabled {
            DIM
        } else if style == Button::Primary {
            DEEP
        } else if active {
            MINT
        } else {
            INK
        };
        if let Some(i) = input {
            c.label(rect, &format!("{}▏", i.text), INK, true, Face::Time);
        } else if label.is_empty() {
            c.label(rect, icon, ink, true, Face::Icon);
        } else if icon.is_empty() {
            c.label(
                rect,
                label,
                ink,
                true,
                if matches!(a, Act::Start | Act::End) {
                    Face::Time
                } else {
                    Face::Button
                },
            );
        } else {
            let face = if style == Button::Primary {
                Face::Heading
            } else {
                Face::Button
            };
            let icon_width = 18;
            let gap = 5;
            let label_width = c
                .text_width(label, face)
                .min((rect.w - icon_width - gap - 8).max(0));
            let left = rect.x + (rect.w - icon_width - gap - label_width) / 2;
            let label_x = left + icon_width + gap;
            c.label(
                r(left, rect.y, icon_width, rect.h),
                icon,
                ink,
                true,
                Face::Icon,
            );
            c.label(
                r(label_x, rect.y, rect.x + rect.w - 4 - label_x, rect.h),
                label,
                ink,
                false,
                face,
            );
        }
        // Disabled controls still intercept clicks in front of the video.
        self.hits.push((rect, a));
    }
    pub(super) fn draw(&mut self) {
        let (w, h) = self.win.size();
        if w < 2 || h < 2 {
            return;
        }
        self.dirty = false;
        self.last_draw = Instant::now();
        self.hits.clear();
        self.needed.clear();
        self.overscan.clear();
        let c = self
            .canvas
            .take()
            .filter(|c| c.fits(&self.win))
            .unwrap_or_else(|| unsafe { Canvas::new(&self.win) });
        let name = self
            .path
            .as_deref()
            .and_then(Path::file_name)
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if self.edit {
            c.fill(r(0, 0, w, h), STAGE);
            self.editor_view(&c, w, h, &name);
        } else {
            self.player_view(&c, w, h, &name);
        }
        if self.edit {
            self.resize_preview();
            self.start_preview();
            self.update_thumbnails();
        }
        let still = if self.edit {
            self.preview.as_deref()
        } else {
            self.opening_picture.as_ref()
        };
        let show = self.path.is_some()
            && (self.native_video
                || (!self.edit
                    && still.is_none()
                    && self.playing
                    && Instant::now() < self.native_grace))
            && (!self.edit || self.edit_run.is_some() || self.playing || still.is_none());
        let covered = if self.full && !self.edit && !self.hide {
            FOOT
        } else {
            0
        };
        self.win.place(
            self.video,
            self.video,
            show,
            covered,
            self.path.is_some() && (self.edit || still.is_some()),
        );
        if !show && let Some(p) = still {
            let dest = self.video_still_rect(p.w, p.h);
            let clip = r(
                self.video.x,
                self.video.y,
                self.video.w,
                (self.video.h - covered).max(0),
            );
            c.clip(clip);
            c.picture(dest, p);
            c.unclip();
        } else if !show {
            if self.path.is_none() && self.engine.is_some() && self.status.is_empty() {
                self.welcome(&c);
            } else {
                c.text(
                    self.video,
                    if !self.playing
                        && self.duration > 0
                        && self.cursor == self.duration
                        && self.status.is_empty()
                    {
                        "재생이 끝났습니다. Space를 누르면 처음부터 재생합니다."
                    } else if self.status.is_empty() {
                        "영상을 여는 중…"
                    } else {
                        &self.status
                    },
                    MUTED,
                    true,
                );
            }
        }
        self.apply_video_view();
        c.present();
        self.canvas = Some(c);
    }
    fn welcome(&mut self, c: &Canvas) {
        let v = self.video;
        let cx = v.x + v.w / 2;
        let cy = v.y + v.h / 2;
        let x = cx - 127;
        let y = cy - 115;
        c.round(r(x, y, 254, 86), 8, 0x384b46);
        for i in 0..3 {
            let fx = x + 7 + 81 * i;
            let inner = r(fx, y + 11, 77, 64);
            c.clip(inner);
            c.fill(inner, 0xb5cbb0);
            c.round(r(fx + 40 - i * 8, y + 17, 23, 23), 12, 0xffe5a7);
            let ridge = fx - i * 8;
            c.polygon(
                &[
                    (fx - 1, y + 50),
                    (ridge + 18, y + 43),
                    (ridge + 43, y + 31),
                    (ridge + 62, y + 48),
                    (ridge + 82, y + 35),
                    (fx + 80, y + 46),
                    (fx + 80, y + 76),
                    (fx - 1, y + 76),
                ],
                0x7fa596,
            );
            c.polygon(
                &[
                    (fx - 1, y + 53),
                    (ridge + 25, y + 48),
                    (ridge + 52, y + 55),
                    (ridge + 78, y + 42),
                    (fx + 80, y + 46),
                    (fx + 80, y + 76),
                    (fx - 1, y + 76),
                ],
                0x467c70,
            );
            c.polygon(
                &[
                    (fx - 1, y + 59),
                    (ridge + 30, y + 69),
                    (ridge + 55, y + 61),
                    (fx + 80, y + 55),
                    (fx + 80, y + 76),
                    (fx - 1, y + 76),
                ],
                0x28564f,
            );
            c.unclip();
        }
        for i in 0..20 {
            for dy in [4, 79] {
                c.round(r(x + 10 + i * 12, y + dy, 6, 3), 1, STAGE);
            }
        }
        c.label(
            r(v.x, cy - 7, v.w, 39),
            "동영상 열기",
            INK,
            true,
            Face::Title,
        );
        c.text(
            r(v.x, cy + 34, v.w, 26),
            "재생할 파일을 이 창에 끌어 놓으세요.",
            MUTED,
            true,
        );
        self.button(
            c,
            r(cx - 58, cy + 78, 116, 35),
            Act::Open,
            "파일 선택",
            Button::Primary,
        );
    }
    fn player_view(&mut self, c: &Canvas, w: i32, h: i32, name: &str) {
        let head = if self.full { 0 } else { 36 };
        let foot = if self.hide { 0 } else { FOOT };
        self.video = r(0, head, w, h - head - if self.full { 0 } else { foot });
        if !self.native_video {
            c.fill(self.video, if self.path.is_some() { 0 } else { STAGE });
        }
        if head > 0 {
            c.fill(r(0, 0, w, head), CHROME);
            self.button(c, r(7, 4, 108, 28), Act::Open, "파일 열기", Button::Raised);
            let zoomed = self.video_zoom_pct != 100;
            if !name.is_empty() {
                c.fill(r(128, 10, 1, 16), LINE);
                c.text(
                    r(142, 0, (w - if zoomed { 386 } else { 316 }).max(0), head),
                    name,
                    MUTED,
                    false,
                );
            }
            if zoomed {
                self.button(
                    c,
                    r(w - 208, 4, 66, 28),
                    Act::VideoZoomReset,
                    &format!("{}%", self.video_zoom_pct),
                    Button::Field,
                );
            }
            self.button(
                c,
                r(w - 136, 4, 88, 28),
                Act::Edit,
                "컷 편집",
                Button::Plain,
            );
            self.button(c, r(w - 38, 4, 29, 28), Act::Help, "", Button::Plain);
            c.fill(r(0, head - 1, w, 1), LINE);
        }
        if foot == 0 {
            return;
        }
        let y = h - foot;
        c.fill(r(0, y, w, foot), CHROME);
        self.seekbar = r(16, y, w - 32, 16);
        self.hits.push((self.seekbar, Act::Seek));
        let progress = ((self.cursor as f64 / self.duration.max(1) as f64).clamp(0., 1.)
            * (w - 32) as f64) as i32;
        c.round(r(16, y + 7, w - 32, 3), 2, LINE);
        c.round(r(16, y + 7, progress, 3), 2, MINT);
        if self.duration > 0 {
            c.round(r(12 + progress, y + 4, 9, 9), 5, MINT);
        }
        let row = y + 20;
        self.button(c, r(13, row - 2, 34, 34), Act::Play, "", Button::Primary);
        self.button(c, r(55, row, 30, 29), Act::Back, "", Button::Plain);
        self.button(c, r(87, row, 30, 29), Act::Forward, "", Button::Plain);
        c.label(
            r(136, row, w - 475, 29),
            &format!(
                "{}.{:01}  /  {}.{:01}",
                short_time(self.cursor),
                self.cursor.max(0) / 100_000 % 10,
                short_time(self.duration),
                self.duration.max(0) / 100_000 % 10
            ),
            INK,
            false,
            Face::Time,
        );
        self.button(
            c,
            r(w - 324, row, 88, 28),
            Act::Speed,
            &format!("속도  {:.1}×", self.rate as f64 / 10.),
            Button::Field,
        );
        self.button(
            c,
            r(w - 229, row, 89, 28),
            Act::Jump,
            &format!("이동  {:.1}초", self.jump as f64 / 10.),
            Button::Field,
        );
        self.button(
            c,
            r(w - 132, row, 83, 28),
            Act::Volume,
            &format!("{}%", self.volume),
            Button::Plain,
        );
        c.fill(r(w - 48, row + 6, 1, 17), LINE);
        self.button(c, r(w - 39, row, 32, 28), Act::Full, "", Button::Plain);
    }

    fn editor_view(&mut self, c: &Canvas, w: i32, h: i32, name: &str) {
        let header = 46;
        let bottom = (h * 29 / 100).clamp(151, 198);
        let top = h - bottom;
        let narrow = w < 900;
        let left = if narrow && self.inspector {
            0
        } else {
            (w / 5).clamp(154, 204)
        };
        let right = if self.inspector {
            (w / 6).clamp(156, 190)
        } else {
            0
        };
        c.fill(r(0, 0, w, header), CHROME);
        self.button(c, r(8, 8, 98, 30), Act::Edit, "플레이어", Button::Plain);
        c.fill(r(111, 13, 1, 20), LINE);
        c.label(
            r(127, 0, 100, header),
            "동영상 편집",
            INK,
            false,
            Face::Heading,
        );
        let zoomed = self.video_zoom_pct != 100;
        c.text(
            r(235, 0, (w - if zoomed { 462 } else { 390 }).max(0), header),
            name,
            MUTED,
            false,
        );
        if zoomed {
            self.button(
                c,
                r(w - 209, 8, 66, 30),
                Act::VideoZoomReset,
                &format!("{}%", self.video_zoom_pct),
                Button::Field,
            );
        }
        self.button(
            c,
            r(w - 135, 7, 123, 32),
            Act::Export,
            if self.export.is_some() {
                "저장 취소"
            } else {
                "내보내기"
            },
            Button::Primary,
        );
        c.fill(r(0, header - 1, w, 1), LINE);
        if left > 0 {
            c.fill(r(0, header, left, top - header), PANEL);
            c.fill(r(left - 1, header, 1, top - header), LINE);
            c.label(
                r(14, header + 8, left - 60, 30),
                "내 미디어",
                INK,
                false,
                Face::Heading,
            );
            self.button(
                c,
                r(left - 43, header + 8, 30, 28),
                Act::Open,
                "",
                Button::Plain,
            );
            let x = 12;
            let y = header + 48;
            let width = left - 2 * x;
            let ph = ((width - 2) * 9 / 16).min((top - y - 102).max(42));
            c.round(r(x, y, width, ph + 48), 7, SURFACE);
            let cover = r(x + 1, y + 1, width - 2, ph);
            if let Some(p) = self.tiles.get(&0) {
                c.picture(cover, p);
            } else {
                c.fill(cover, STAGE);
            }
            self.hits.push((r(x, y, width, ph + 48), Act::Media));
            c.text(r(x + 8, y + ph + 3, width - 16, 23), name, INK, false);
            let meta = self
                .source
                .as_ref()
                .map(|s| format!("{} × {}   ·   {:.2} fps", s.width, s.height, s.fps))
                .unwrap_or_default();
            c.label(
                r(x + 8, y + ph + 26, width - 16, 18),
                &meta,
                MUTED,
                false,
                Face::Caption,
            );
            self.button(
                c,
                r(x, y + ph + 58, width, 29),
                Act::Add,
                "타임라인에 추가",
                Button::Raised,
            );
        }
        self.needed.push(0);
        let mid = w - left - right;
        self.video = r(left + 8, header + 8, mid - 16, top - header - 57);
        c.fill(self.video, 0);
        let preview_y = top - 40;
        let cx = left + mid / 2;
        self.button(
            c,
            r(cx - 61, preview_y, 30, 30),
            Act::Prev,
            "",
            Button::Plain,
        );
        self.button(
            c,
            r(cx - 17, preview_y - 2, 34, 34),
            Act::Play,
            "",
            Button::Primary,
        );
        self.button(
            c,
            r(cx + 31, preview_y, 30, 30),
            Act::Next,
            "",
            Button::Plain,
        );
        if mid >= 350 {
            c.label(
                r(left + 14, preview_y, mid / 2 - 79, 30),
                &clock(self.output_time()),
                MINT,
                false,
                Face::Time,
            );
        }
        if right > 0 {
            let x = w - right;
            c.fill(r(x, header, right, top - header), PANEL);
            c.fill(r(x, header, 1, top - header), LINE);
            c.label(
                r(x + 14, header + 8, right - 28, 30),
                "클립 속성",
                INK,
                false,
                Face::Heading,
            );
            let clip = self.trim.or(self.timeline.clip());
            for (i, (label, a)) in [("시작점", Act::Start), ("종료점", Act::End)]
                .into_iter()
                .enumerate()
            {
                let y = header + 46 + i as i32 * 53;
                c.label(
                    r(x + 14, y, right - 28, 18),
                    label,
                    MUTED,
                    false,
                    Face::Caption,
                );
                let value = clip
                    .map(|p| clock(if i == 0 { p.start } else { p.end }))
                    .unwrap_or_else(|| "—".into());
                self.button(
                    c,
                    r(x + 14, y + 20, right - 28, 27),
                    a,
                    &value,
                    Button::Field,
                );
            }
            if let Some(p) = clip {
                let y = header + 161;
                c.fill(r(x + 14, y, right - 28, 1), LINE);
                c.label(
                    r(x + 14, y + 6, 35, 22),
                    "길이",
                    MUTED,
                    false,
                    Face::Caption,
                );
                c.label(
                    r(x + 14, y + 27, right - 28, 22),
                    &clock(p.len()),
                    INK,
                    false,
                    Face::Time,
                );
            }
        }
        self.timeline_view(c, w, h, top, name);
    }
    fn timeline_view(&mut self, c: &Canvas, w: i32, h: i32, top: i32, name: &str) {
        c.fill(r(0, top, w, h - top), CHROME);
        c.fill(r(0, top, w, 1), LINE);
        let row = top + 5;
        c.label(r(15, row, 82, 31), "타임라인", INK, false, Face::Heading);
        c.fill(r(96, row + 8, 1, 16), LINE);
        let mut x = 104;
        for (a, label, width) in [
            (Act::Undo, "", 31),
            (Act::Redo, "", 31),
            (Act::Split, "분할", 64),
            (Act::Dup, "복제", 64),
            (Act::Del, "삭제", 64),
        ] {
            self.button(c, r(x, row, width, 30), a, label, Button::Plain);
            x += width + 2;
        }
        self.button(
            c,
            r(x + 4, row, if w < 900 { 96 } else { 80 }, 30),
            Act::Inspector,
            if w < 900 && self.inspector {
                "미디어"
            } else {
                "속성"
            },
            Button::Plain,
        );
        self.button(c, r(w - 151, row, 30, 30), Act::Minus, "", Button::Plain);
        self.button(c, r(w - 119, row, 30, 30), Act::Plus, "", Button::Plain);
        self.button(c, r(w - 83, row, 73, 30), Act::Fit, "맞춤", Button::Raised);
        self.track = r(15, top + 65, w - 30, (h - top - 101).clamp(46, 94));
        let tr = self.track;
        let ruler = r(tr.x, top + 39, tr.w, 26);
        self.hits.push((ruler, Act::Ruler));
        self.hits.push((tr, Act::Ruler));
        c.fill(tr, 0x111819);
        let span = self.visible();
        let target = (span as f64 * 105. / tr.w.max(1) as f64).max(1.);
        let pow = 10f64.powf(target.log10().floor());
        let step = ([1., 2., 5., 10.]
            .into_iter()
            .find(|n| n * pow >= target)
            .unwrap_or(10.)
            * pow)
            .round()
            .max(1.) as i64;
        let minor = (step / 5).max(1);
        let mut t = self.pan / step * step;
        c.clip(ruler);
        while t <= self.pan + span {
            let x = self.x_at(t);
            c.label(
                r(x + 4, ruler.y, 100, 18),
                &if step >= SECOND {
                    short_time(t)
                } else {
                    clock(t)
                },
                MUTED,
                false,
                Face::Caption,
            );
            c.fill(r(x, tr.y - 8, 1, 7), DIM);
            for k in 1..5 {
                c.fill(r(self.x_at(t + minor * k), tr.y - 4, 1, 3), LINE);
            }
            t += step;
        }
        c.unclip();
        let mut offset = 0;
        for i in 0..self.timeline.clips().len() {
            let orig = self.timeline.clips()[i];
            let selected = i == self.timeline.selected();
            let clip = if selected {
                self.trim.unwrap_or(orig)
            } else {
                orig
            };
            let start = self.x_at(offset);
            let end = self.x_at(offset + clip.len());
            offset += orig.len();
            let lo = start.max(tr.x);
            let hi = end.min(tr.x + tr.w);
            if hi <= lo {
                continue;
            }
            let rect = r(lo, tr.y, hi - lo, tr.h);
            self.hits.push((rect, Act::Clip(i)));
            c.clip(rect);
            c.fill(rect, if selected { MINT } else { 0x566564 });
            let inner = r(
                (start + 2).max(lo),
                tr.y + 2,
                (end - 2).min(hi) - (start + 2).max(lo),
                tr.h - 4,
            );
            c.clip(inner);
            c.fill(inner, if selected { 0x2d4a41 } else { SURFACE });
            let strip_h = tr.h - 24;
            let tile = (strip_h * 16 / 9).max(56);
            let mut j = (lo - start) / tile;
            let first_visible = j;
            let tile_span = tile as f64 * span as f64 / (tr.w - 1).max(1) as f64;
            let time_at = |app: &App, index: i32| {
                let t = (clip.start + (index as f64 * tile_span).round() as i64).min(clip.end - 1);
                if app.frames.is_empty() {
                    t
                } else {
                    app.snap(t).clamp(clip.start, app.last_frame(clip))
                }
            };
            while start + j * tile < hi {
                let x = start + j * tile;
                let time = time_at(self, j);
                self.needed.push(time);
                let tile_r = r(x, tr.y + 2, tile, strip_h);
                if let Some((_, p)) = Self::nearby_frame(&self.tiles, time, clip)
                    .filter(|(t, _)| t.abs_diff(time) <= (2. * tile_span).min(2_000_000.) as u64)
                {
                    c.picture(tile_r, p);
                } else {
                    c.fill(tile_r, 0x253330);
                }
                j += 1;
            }
            for index in [first_visible - 2, first_visible - 1, j, j + 1] {
                if index >= 0 && start + index * tile < end {
                    self.overscan.push(time_at(self, index));
                }
            }
            c.label(
                r(lo + 10, tr.y + tr.h - 22, hi - lo - 18, 19),
                &format!("클립 {}   ·   {}     {}", i + 1, name, clock(clip.len())),
                INK,
                false,
                Face::Caption,
            );
            c.unclip();
            if selected {
                for x in [start, end - 6] {
                    c.fill(r(x, tr.y, 6, tr.h), MINT);
                    c.round(r(x + 2, tr.y + tr.h / 2 - 7, 2, 14), 1, DEEP);
                }
            }
            c.unclip();
        }
        if self.timeline.total() == 0 {
            c.text(tr, "미디어를 타임라인에 추가하세요", MUTED, true);
        }
        let x = self.x_at(self.output_time());
        if (tr.x..=tr.x + tr.w).contains(&x) {
            c.fill(
                r(x - 1, ruler.y + 11, 2, tr.y + tr.h - ruler.y - 11),
                0xffdf9d,
            );
            c.polygon(
                &[
                    (x - 5, ruler.y + 5),
                    (x + 5, ruler.y + 5),
                    (x + 5, ruler.y + 11),
                    (x, ruler.y + 16),
                    (x - 5, ruler.y + 11),
                ],
                0xffcf7b,
            );
        }
        self.scroll = r(tr.x, tr.y + tr.h + 2, tr.w, 9);
        self.hits.push((self.scroll, Act::Pan));
        let total = self.timeline.total().max(1) as f64;
        c.round(
            r(
                tr.x + (self.pan as f64 / total * tr.w as f64) as i32,
                self.scroll.y + 2,
                ((span as f64 / total * tr.w as f64) as i32).clamp(4, tr.w),
                4,
            ),
            2,
            0x465452,
        );
        let hint = match self.hover {
            Some(Act::Undo) => "실행 취소   Ctrl+Z",
            Some(Act::Redo) => "다시 실행   Ctrl+Y",
            Some(Act::Prev) => "이전 프레임   ←",
            Some(Act::Next) => "다음 프레임   →",
            Some(Act::Split) if !self.enabled(Act::Split) => "클립 안에서 나눌 프레임을 선택하세요",
            Some(Act::Split) => "재생선에서 가장 가까운 프레임 경계로 분할   S",
            Some(Act::Clip(_)) => {
                "영상 띠로 탐색   ·   가장자리로 자르기   ·   클립 이름을 끌어 순서 변경"
            }
            Some(Act::Fit) => "전체 타임라인 보기",
            _ => "← →  한 프레임 이동     ·     Ctrl + 휠  확대",
        };
        c.label(
            r(15, h - 24, w - 237, 21),
            if self.status.is_empty() {
                hint
            } else {
                &self.status
            },
            MUTED,
            false,
            Face::Caption,
        );
        c.label(
            r(w - 215, h - 24, 205, 21),
            &format!(
                "{}개 클립  ·  {}",
                self.timeline.clips().len(),
                clock(self.timeline.total())
            ),
            MUTED,
            true,
            Face::Caption,
        );
    }
}
