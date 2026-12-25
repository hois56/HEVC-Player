use crate::{
    media::{Job, Picture, Source},
    timeline::{Clip, Timeline, nearest},
    vlc::Engine,
    window::*,
};
#[cfg(test)]
#[path = "interaction_tests.rs"]
mod interaction_tests;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::*,
    WindowsAndMessaging::{SW_HIDE, ShowWindow},
};

const SECOND: i64 = 1_000_000;
const VIDEO_ZOOM_STEPS: &[i32] = &[
    100, 110, 125, 140, 160, 180, 200, 225, 250, 275, 300, 350, 400,
];
mod view;
pub fn clock(t: i64) -> String {
    let ms = (t.max(0) + 500) / 1000;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}
fn parse_time(s: &str) -> Option<i64> {
    let mut seconds = 0.;
    for p in s.trim().split(':') {
        let n = p.parse::<f64>().ok()?;
        if n < 0. || !n.is_finite() {
            return None;
        }
        seconds = seconds * 60. + n;
    }
    Some((seconds * 1e6).round() as i64)
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Act {
    Open,
    Edit,
    Play,
    Full,
    Help,
    Seek,
    Back,
    Forward,
    Speed,
    Jump,
    Volume,
    Export,
    Undo,
    Redo,
    Split,
    Dup,
    Del,
    Minus,
    Plus,
    Fit,
    Add,
    Start,
    End,
    Prev,
    Next,
    Ruler,
    Clip(usize),
    Media,
    Pan,
    Inspector,
    VideoZoomReset,
}
#[derive(Clone, Copy)]
enum Drag {
    Seek,
    Ruler,
    Clip {
        idx: usize,
        x: i32,
        edge: i32,
        original: Clip,
        scale: f64,
        moved: bool,
    },
    Pan {
        i: i32,
        origin: i64,
    },
    Media,
    Video {
        x: i32,
        y: i32,
        origin: (f64, f64),
        moved: bool,
    },
}
enum Msg {
    OpeningPicture(u64, Option<Picture>),
    Update(crate::update::Ready),
    Engine(Result<Engine, String>),
    Meta(u64, Result<Source, String>),
    Frames(u64, Result<Vec<i64>, String>),
    Photo(u64, u64, i64, Picture),
    PhotosDone(u64, u64),
    Thumbnail(u64, u64, i64, Picture),
    ThumbnailsDone(u64, u64, Vec<i64>),
    Export(Result<(), String>),
    Progress(usize, usize),
}
#[derive(Clone)]
struct MediaSender {
    tx: Sender<Msg>,
    hwnd: usize,
    pending: Arc<AtomicBool>,
}
impl MediaSender {
    fn send(&self, msg: Msg) -> Result<(), mpsc::SendError<Msg>> {
        self.tx.send(msg)?;
        if !self.pending.swap(true, Ordering::AcqRel) {
            wake_for_media(self.hwnd);
        }
        Ok(())
    }
}
fn spawn(f: impl FnOnce() + Send + 'static) {
    thread::spawn(f);
}
struct Input {
    field: Act,
    text: String,
    fresh: bool,
}
struct ThumbnailJob {
    id: u64,
    targets: Vec<i64>,
    job: Arc<Job>,
}
struct PreviewJob {
    first: i64,
    last: i64,
    delivered: bool,
    background: bool,
    job: Arc<Job>,
}
// VLC reports the source time less often than the window is painted.
// Interpolate only for a short interval after a fresh decoder timestamp.
struct PlaybackClock {
    sample: i64,
    observed: Instant,
    anchor: i64,
    anchor_at: Instant,
    rate: i32,
}
impl PlaybackClock {
    fn new(sample: i64, now: Instant, rate: i32) -> Self {
        Self {
            sample,
            observed: now,
            anchor: sample,
            anchor_at: now,
            rate,
        }
    }
    fn position(&mut self, sample: i64, now: Instant, rate: i32) -> i64 {
        if sample != self.sample {
            *self = Self::new(sample, now, rate);
        }
        let limit = self.observed + Duration::from_millis(350);
        let elapsed = now.min(limit).saturating_duration_since(self.anchor_at);
        let time = self.anchor + elapsed.as_micros() as i64 * self.rate as i64 / 10;
        if self.rate != rate {
            self.anchor = time;
            self.anchor_at = now;
            self.rate = rate;
        }
        time
    }
}
fn profile_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}
fn read_prefs() -> (i32, i32) {
    read_profile(&profile_root())
}
fn read_profile(root: &Path) -> (i32, i32) {
    let p = [
        "HEVCPlayer/preferences.json",
        "HEVCPlayerRust/preferences.json",
        "HEVCPlayer/settings.json",
    ]
    .iter()
    .find_map(|name| {
        let bytes = fs::read(root.join(name)).ok()?;
        serde_json::from_slice::<serde_json::Value>(&bytes).ok()
    });
    let n = |key: &str, previous_key: &str, d: i32, max: i32| {
        p.as_ref()
            .and_then(|p| {
                p[key]
                    .as_i64()
                    .or_else(|| p[previous_key].as_f64().map(|v| (v * 10.).round() as i64))
            })
            .and_then(|v| i32::try_from(v).ok())
            .filter(|n| (1..=max).contains(n))
            .unwrap_or(d)
    };
    (
        n("rate", "PlaybackRate", 10, 20),
        n("jump", "JumpSeconds", 50, 100),
    )
}
fn save_prefs(rate: i32, jump: i32) {
    use std::io::Write;
    let path = profile_root().join("HEVCPlayer/preferences.json");
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
        if let Ok(mut f) = tempfile::NamedTempFile::new_in(dir) {
            if write!(f, "{}", serde_json::json!({"rate":rate,"jump":jump})).is_ok() {
                let _ = f.persist(path);
            }
        }
    }
}
pub struct App {
    win: Window,
    canvas: Option<Canvas>,
    base: PathBuf,
    rx: Receiver<Msg>,
    tx: MediaSender,
    engine: Option<Engine>,
    update: Option<crate::update::Ready>,
    path: Option<PathBuf>,
    software: bool,
    edit: bool,
    full: bool,
    hide: bool,
    inspector: bool,
    drag: Option<Drag>,
    typing: Option<Input>,
    hits: Vec<(Rect, Act)>,
    hover: Option<Act>,
    last_mouse: Option<(i32, i32)>,
    activity: Instant,
    last_draw: Instant,
    last_seek: Instant,
    pending_seek: Option<Instant>,
    sent_seek: Option<i64>,
    dirty: bool,
    closing: bool,
    status: String,
    rate: i32,
    jump: i32,
    volume: i32,
    unmute: i32,
    wheel: i32,
    thumb_wheel: Option<Act>,
    generation: u64,
    source: Option<Source>,
    frames: Vec<i64>,
    loading: bool,
    index_job: Option<Arc<Job>>,
    timeline: Timeline,
    duration: i64,
    cursor: i64,
    // Exact parked output position, independent of the frame used for a still.
    pointer_time: Option<i64>,
    playing: bool,
    restart: Option<(i64, bool)>,
    native_grace: Instant,
    // The last clip in the source range currently owned by the VLC input.
    edit_run: Option<usize>,
    playback_clock: Option<PlaybackClock>,
    edit_finished: bool,
    bounded_input: bool,
    native_video: bool,
    opening_job: Option<Arc<Job>>,
    opening_picture: Option<Picture>,
    opening_handoff: Option<Instant>,
    preview: Option<Arc<Picture>>,
    preview_time: i64,
    preview_job: Option<PreviewJob>,
    preview_size: (i32, i32),
    sharp_frames: BTreeMap<i64, Arc<Picture>>,
    prefetched: HashSet<i64>,
    scrub_backwards: bool,
    serial: u64,
    want_preview: Option<i64>,
    tiles: BTreeMap<i64, Picture>,
    miss: HashSet<i64>,
    needed: Vec<i64>,
    overscan: Vec<i64>,
    thumbnail_jobs: Vec<ThumbnailJob>,
    next_thumbnail_id: u64,
    zoom: f64,
    pan: i64,
    video_zoom_pct: i32,
    video_focus: (f64, f64),
    applied_video_crop: Option<Option<String>>,
    trim: Option<Clip>,
    export: Option<Arc<Job>>,
    track: Rect,
    video: Rect,
    seekbar: Rect,
    scroll: Rect,
}
impl App {
    pub fn new(base: PathBuf, path: Option<PathBuf>) -> Result<Self, String> {
        // Load VLC and its plugin index while the main thread creates the
        // native windows. Only the UI thread attaches and controls the player.
        let (handoff, host) = mpsc::channel::<MediaSender>();
        let b = base.clone();
        spawn(move || {
            let engine = Engine::new(&b);
            if let Ok(s) = host.recv() {
                let _ = s.send(Msg::Engine(engine));
            }
        });
        let win = unsafe { Window::create()? };
        let (tx, rx) = mpsc::channel();
        let tx = MediaSender {
            tx,
            hwnd: win.hwnd as usize,
            pending: Arc::new(AtomicBool::new(false)),
        };
        let _ = handoff.send(tx.clone());
        let now = Instant::now();
        let (rate, jump) = read_prefs();
        let mut app = Self {
            win,
            canvas: None,
            base,
            rx,
            tx,
            engine: None,
            update: None,
            path,
            software: false,
            edit: false,
            full: false,
            hide: false,
            inspector: true,
            drag: None,
            typing: None,
            hits: vec![],
            hover: None,
            last_mouse: None,
            activity: now,
            last_draw: now,
            last_seek: now - Duration::from_secs(1),
            pending_seek: None,
            sent_seek: None,
            dirty: true,
            closing: false,
            status: String::new(),
            rate,
            jump,
            volume: 70,
            unmute: 70,
            wheel: 0,
            thumb_wheel: None,
            generation: 0,
            source: None,
            frames: vec![],
            loading: false,
            index_job: None,
            timeline: Timeline::default(),
            duration: 0,
            cursor: 0,
            pointer_time: None,
            playing: false,
            restart: None,
            native_grace: now,
            edit_run: None,
            playback_clock: None,
            edit_finished: false,
            bounded_input: false,
            native_video: false,
            opening_job: None,
            opening_picture: None,
            opening_handoff: None,
            preview: None,
            preview_time: 0,
            preview_job: None,
            preview_size: (0, 0),
            sharp_frames: BTreeMap::new(),
            prefetched: HashSet::new(),
            scrub_backwards: false,
            serial: 0,
            want_preview: None,
            tiles: BTreeMap::new(),
            miss: HashSet::new(),
            needed: vec![],
            overscan: vec![],
            thumbnail_jobs: Vec::new(),
            next_thumbnail_id: 0,
            zoom: 1.,
            pan: 0,
            video_zoom_pct: 100,
            video_focus: (0.5, 0.5),
            applied_video_crop: None,
            trim: None,
            export: None,
            track: Rect::default(),
            video: Rect::default(),
            seekbar: Rect::default(),
            scroll: Rect::default(),
        };
        // A ready engine can start reading the file during font registration.
        app.prepare_opening_picture();
        app.receive();
        unsafe { app.win.prepare_graphics() };
        Ok(app)
    }
    fn apply_audio(&self) {
        if let Some(e) = &self.engine {
            e.volume(self.volume);
            e.rate(self.rate);
        }
    }
    fn apply_volume(&self) {
        if let Some(e) = &self.engine {
            e.volume(self.volume);
        }
    }
    fn clear_opening_picture(&mut self) {
        self.opening_picture = None;
        self.opening_handoff = None;
        if let Some(job) = self.opening_job.take() {
            job.cancel();
        }
    }
    fn prepare_opening_picture(&mut self) {
        self.clear_opening_picture();
        let Some(path) = self.path.clone() else {
            return;
        };
        let ext = path.extension().unwrap_or_default().to_string_lossy();
        if self.edit
            || path.to_string_lossy().starts_with(r"\\")
            || !matches!(ext.to_ascii_lowercase().as_str(), "mp4" | "mov" | "m4v")
        {
            return;
        }
        let Ok(job) = Job::new() else { return };
        let job = Arc::new(job);
        self.opening_job = Some(job.clone());
        let tools = self.base.join("ffmpeg");
        let (w, h) = self.win.size();
        let h = h - if self.full { 0 } else { 36 + view::FOOT };
        let scale = (1080.0 / w.max(1) as f64)
            .min(720.0 / h.max(1) as f64)
            .min(1.);
        let (w, h) = (
            ((w as f64 * scale) as i32).max(2) & !1,
            ((h as f64 * scale) as i32).max(2) & !1,
        );
        let (tx, generation) = (self.tx.clone(), self.generation);
        spawn(move || {
            let picture = Source::opening_picture(&path, &tools, w, h, &job);
            let _ = tx.send(Msg::OpeningPicture(generation, picture));
        });
    }
    fn start_file(&mut self) {
        self.pending_seek = None;
        self.sent_seek = None;
        self.playback_clock = None;
        self.native_video = false;
        self.applied_video_crop = None;
        self.playing = false;
        self.win.playback_timer(15);
        self.bounded_input = false;
        self.edit_run = None;
        self.edit_finished = false;
        if let (Some(p), Some(e)) = (&self.path, &self.engine) {
            match e.open(p, self.software) {
                Ok(()) => {
                    self.apply_audio();
                    self.status = String::new();
                    self.playing = true;
                    if self.edit {
                        self.restart = Some((self.cursor, true));
                        self.playing = false;
                    }
                    self.native_grace = Instant::now() + Duration::from_millis(200);
                }
                Err(s) => self.status = s,
            }
        }
    }
    fn cancel_photo(&mut self) {
        self.serial += 1;
        self.want_preview = None;
        if let Some(work) = self.preview_job.take() {
            work.job.cancel();
        }
    }
    fn open(&mut self, path: PathBuf) {
        if self.export.is_some() {
            return;
        }
        if !path.is_file() {
            self.status = "파일을 찾을 수 없습니다.".into();
            return;
        }
        self.cancel_photo();
        if let Some(j) = self.index_job.take() {
            j.cancel();
        }
        self.cancel_thumbnails();
        self.generation += 1;
        self.path = Some(path);
        self.software = false;
        self.preview = None;
        self.sharp_frames.clear();
        self.prefetched.clear();
        self.preview_time = 0;
        self.source = None;
        self.frames.clear();
        self.loading = false;
        self.tiles.clear();
        self.miss.clear();
        self.needed.clear();
        self.timeline.reset(0);
        self.duration = 0;
        self.cursor = 0;
        self.pointer_time = None;
        self.pan = 0;
        self.zoom = 1.;
        self.reset_video_zoom();
        self.drag = None;
        self.trim = None;
        self.typing = None;
        self.restart = None;
        self.prepare_opening_picture();
        self.start_file();
        if self.edit {
            self.load_editor();
        }
        self.dirty = true;
    }
    fn load_editor(&mut self) {
        if self.source.is_some() || self.loading {
            return;
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        let Ok(j) = Job::new().map(Arc::new) else {
            self.status = "프레임 작업을 시작할 수 없습니다.".into();
            return;
        };
        self.index_job = Some(j.clone());
        self.loading = true;
        let tools = self.base.join("ffmpeg");
        let tx = self.tx.clone();
        let g = self.generation;
        let dur = self.duration;
        spawn(move || match Source::probe(&path, &tools, dur, &j) {
            Ok(src) => {
                let _ = tx.send(Msg::Meta(g, Ok(src.clone())));
                let _ = tx.send(Msg::Frames(g, src.frames(&j)));
            }
            Err(e) => {
                let _ = tx.send(Msg::Meta(g, Err(e)));
            }
        });
    }
    fn receive(&mut self) {
        self.tx.pending.store(false, Ordering::Release);
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::OpeningPicture(g, picture) if g == self.generation => {
                    if self.opening_job.take().is_some()
                        && !self.edit
                        && !self.native_video
                        && self.status.is_empty()
                    {
                        self.opening_picture = picture;
                    }
                }
                Msg::Update(update) => {
                    self.win.update_notice(&update.version);
                    self.update = Some(update);
                }
                Msg::Engine(r) => match r {
                    Ok(e) => {
                        e.attach(self.win.video);
                        self.engine = Some(e);
                        self.start_file();
                    }
                    Err(e) => self.status = format!("재생 엔진 오류 · {e}"),
                },
                Msg::Meta(g, r) if g == self.generation => match r {
                    Ok(s) => {
                        self.duration = s.duration.max(self.duration);
                        self.timeline.reset(self.duration);
                        self.source = Some(s);
                        if self.edit && !self.playing {
                            self.want_preview = Some(self.cursor);
                        }
                        self.status = "프레임 시각을 읽는 중…".into();
                    }
                    Err(e) => {
                        self.loading = false;
                        self.status = e;
                    }
                },
                Msg::Frames(g, r) if g == self.generation => {
                    self.loading = false;
                    self.index_job = None;
                    match r {
                        Ok(f) => {
                            if let Some(s) = &mut self.source {
                                let end = f.last().copied().unwrap_or(0);
                                if s.duration <= end {
                                    s.duration = end + (1e6 / s.fps).round() as i64;
                                }
                                self.duration = s.duration;
                                // Full-frame indexing must not interrupt a preview
                                // that already started using container metadata.
                                if self.timeline.total() != s.duration {
                                    self.timeline.reset(s.duration);
                                }
                            }
                            self.frames = f;
                            self.status = String::new();
                            if self.edit && !self.playing {
                                self.cursor = self.snap(self.cursor);
                                self.want_preview = Some(self.cursor);
                            }
                        }
                        Err(e) => self.status = e,
                    }
                }
                Msg::PhotosDone(g, n) if g == self.generation && n == self.serial => {
                    self.preview_job = None;
                    continue;
                }
                Msg::Photo(g, n, time, p) if g == self.generation && n == self.serial => {
                    if let Some(work) = &mut self.preview_job {
                        work.delivered = true;
                    }
                    let image = Arc::new(p);
                    self.sharp_frames.insert(time, image.clone());
                    let limit = (96 * 1024 * 1024 / image.bytes.len().max(1)).clamp(2, 192);
                    if self.sharp_frames.len() > limit {
                        let evict = *self
                            .sharp_frames
                            .keys()
                            .max_by_key(|&&p| {
                                (
                                    p != self.cursor,
                                    !self.prefetched.contains(&p),
                                    p.abs_diff(self.cursor),
                                )
                            })
                            .unwrap();
                        self.sharp_frames.remove(&evict);
                    }
                    if self.preview.is_none()
                        || time == self.cursor
                        || (time.abs_diff(self.cursor) < self.preview_time.abs_diff(self.cursor)
                            && self
                                .timeline
                                .clip()
                                .is_some_and(|clip| (clip.start..clip.end).contains(&time)))
                    {
                        self.preview = Some(image);
                        self.preview_time = time;
                    } else {
                        continue;
                    }
                }
                Msg::Thumbnail(g, id, t, p)
                    if g == self.generation
                        && self.thumbnail_jobs.iter().any(|work| work.id == id) =>
                {
                    self.tiles.insert(t, p);
                    if !self.needed.contains(&t)
                        && self.needed.iter().all(|p| self.tiles.contains_key(p))
                    {
                        continue;
                    }
                }
                Msg::ThumbnailsDone(g, id, failed) if g == self.generation => {
                    let Some(i) = self.thumbnail_jobs.iter().position(|work| work.id == id) else {
                        continue;
                    };
                    self.thumbnail_jobs.swap_remove(i);
                    self.miss.extend(failed);
                    continue;
                }
                Msg::Export(r) => {
                    self.export = None;
                    self.status = match r {
                        Ok(()) => "MP4 저장 완료".into(),
                        Err(e) => e,
                    };
                }
                Msg::Progress(n, total) => self.status = format!("내보내는 중  {n} / {total} 구간"),
                _ => continue,
            };
            self.dirty = true;
        }
        if self.tiles.len() > 384 {
            // Keep visible frames and their neighbors for the next scrub or zoom.
            let mut keys: Vec<_> = self.tiles.keys().copied().collect();
            keys.sort_by_cached_key(|&t| {
                self.needed
                    .iter()
                    .map(|v| v.abs_diff(t))
                    .min()
                    .unwrap_or(u64::MAX)
            });
            for key in &keys[320..] {
                self.tiles.remove(key);
            }
        }
    }
    fn snap(&self, t: i64) -> i64 {
        nearest(&self.frames, t.clamp(0, self.duration.max(0)))
    }
    fn seek(&mut self, t: i64, finalize: bool) {
        self.clear_opening_picture();
        let previous = self.cursor;
        self.playback_clock = None;
        self.pointer_time = None;
        self.cursor = if self.edit && finalize {
            self.snap(t)
        } else {
            t.max(0)
        };
        self.cursor = self.cursor.min(self.duration.max(0));
        if self.edit {
            self.edit_run = None;
            self.edit_finished = false;
            if !finalize && self.bounded_input && self.preview.is_none() && self.tiles.is_empty() {
                self.start_file();
            }
            if self.restart.is_some() {
                self.restart = Some((self.cursor, true));
            }
            self.playing = false;
            self.scrub_backwards = self.cursor < previous && previous - self.cursor < 500_000;
            self.request_scrub_frame(finalize);
        } else {
            self.queue_seek(finalize);
            self.dirty = true;
            return;
        }
        if let Some(e) = &self.engine {
            if e.state() == 3 && self.restart.is_none() {
                e.pause(true);
            }
            if self.restart.is_none()
                && !self.bounded_input
                && self.preview.is_none()
                && (finalize || self.last_seek.elapsed() >= Duration::from_millis(55))
                && !matches!(e.state(), 5 | 6)
            {
                e.seek(self.cursor);
                self.last_seek = Instant::now();
                self.native_grace = Instant::now() + Duration::from_millis(220);
            }
        }
        self.dirty = true;
    }
    // The first jump is immediate. Coalesce key repeat and drag events instead
    // of repeatedly flushing the decoder before it can display a frame.
    fn queue_seek(&mut self, finalize: bool) {
        if let Some((target, _)) = &mut self.restart {
            *target = self.cursor;
            return;
        }
        let now = Instant::now();
        if self.sent_seek == Some(self.cursor) && now < self.native_grace {
            self.pending_seek = None;
            return;
        }
        if self.sent_seek.is_none()
            || now.duration_since(self.last_seek) >= Duration::from_millis(110)
        {
            self.send_seek(now);
        } else {
            let due = self.last_seek + Duration::from_millis(110);
            self.pending_seek = Some(if finalize {
                due.min(now + Duration::from_millis(45))
            } else {
                due
            });
            self.win.playback_timer(15);
        }
    }
    fn send_seek(&mut self, now: Instant) {
        self.pending_seek = None;
        if let Some(e) = &self.engine {
            if matches!(e.state(), 5 | 6) {
                // An ended VLC input needs fresh media. EOF is not a user pause.
                self.start_file();
                if !self.playing {
                    return;
                }
                self.restart = Some((self.cursor, false));
            } else {
                e.seek(self.cursor);
            }
            self.sent_seek = Some(self.cursor);
            self.last_seek = now;
            self.native_grace = now + Duration::from_millis(220);
        }
    }
    fn output_time(&self) -> i64 {
        if let Some(t) = self.pointer_time {
            return t;
        }
        self.timeline
            .clip()
            .map(|c| {
                self.timeline.offset(self.timeline.selected())
                    + (self.cursor - c.start).clamp(0, c.len())
            })
            .unwrap_or(0)
    }
    fn output_seek(&mut self, t: i64, done: bool) {
        let t = t.clamp(0, self.timeline.total());
        if let Some((i, s)) = self.timeline.locate(t) {
            let c = self.timeline.clips()[i];
            let frame = self.snap(s).clamp(c.start, self.last_frame(c));
            let changed = self.pointer_time.is_none()
                || self.edit_run.is_some()
                || self.cursor != frame
                || self.timeline.selected() != i;
            self.timeline.select(i);
            if changed || done {
                self.seek(frame, done);
            }
            self.pointer_time = Some(t);
            self.dirty = true;
        }
    }
    fn last_frame(&self, c: Clip) -> i64 {
        let i = self.frames.partition_point(|&p| p < c.end);
        self.frames
            .get(i.saturating_sub(1))
            .copied()
            .unwrap_or(c.end - 1)
            .clamp(c.start, c.end - 1)
    }
    fn split_point(&self) -> Option<i64> {
        let c = self.timeline.clip()?;
        let t = c.start + (self.output_time() - self.timeline.offset(self.timeline.selected()));
        if t <= c.start || t >= c.end || self.timeline.clips().len() >= 100 {
            return None;
        }
        let lo = self.frames.partition_point(|&f| f <= c.start);
        let hi = self.frames.partition_point(|&f| f < c.end);
        (lo < hi).then(|| nearest(&self.frames[lo..hi], t))
    }
    fn step(&mut self, d: i32) {
        let Some(c) = self.timeline.clip() else {
            return;
        };
        if self.frames.is_empty() {
            return;
        }
        let t = self.snap(self.cursor);
        let i = self.frames.partition_point(|&v| v < t) as i64;
        let next = self.frames.get((i + d as i64) as usize).copied();
        if let Some(t) = next.filter(|&v| v >= c.start && v < c.end) {
            self.seek(t, true);
        } else {
            let j = self.timeline.selected() as i64 + d as i64;
            if let Some(&n) = self.timeline.clips().get(j as usize) {
                self.timeline.select(j as usize);
                self.seek(if d > 0 { n.start } else { self.last_frame(n) }, true);
            }
        }
    }
    fn play_edit_run(&mut self, start: i64) {
        let Some(clip) = self.timeline.clip() else {
            return;
        };
        let last = self.timeline.run_end();
        let start = start.clamp(clip.start, clip.end - 1);
        let span = Clip {
            start,
            end: self.timeline.clips()[last].end,
        };
        let (Some(engine), Some(path)) = (&self.engine, &self.path) else {
            return;
        };
        match engine.open_range(path, self.software, Some(span)) {
            Ok(()) => {
                let first_frame = self.snap(start).clamp(clip.start, self.last_frame(clip));
                if let Some(image) = self.sharp_frames.get(&first_frame) {
                    self.preview = Some(image.clone());
                    self.preview_time = first_frame;
                }
                if !self
                    .preview_job
                    .as_ref()
                    .is_some_and(|work| (work.first..=work.last).contains(&first_frame))
                {
                    self.cancel_photo();
                }
                self.want_preview = (self.preview.is_none() || self.preview_time != first_frame)
                    .then_some(first_frame);
                self.pointer_time = None;
                self.playback_clock = None;
                self.bounded_input = true;
                self.edit_run = Some(last);
                self.restart = None;
                self.cursor = start;
                self.playing = true;
                self.native_video = false;
                self.applied_video_crop = None;
                self.apply_audio();
            }
            Err(error) => {
                self.edit_run = None;
                self.playing = false;
                self.status = error;
            }
        }
        self.dirty = true;
    }
    fn update_edit_playback(&mut self, state: i32, time: i64, last: usize) {
        if state == 6 {
            if let Some(next) = self.timeline.clips().get(last + 1).copied() {
                self.timeline.select(last + 1);
                self.play_edit_run(next.start);
            } else {
                self.timeline.select(last);
                if let Some(clip) = self.timeline.clip() {
                    self.seek(self.last_frame(clip), true);
                    self.pointer_time = Some(self.timeline.total());
                    self.edit_finished = true;
                }
            }
            return;
        }
        if state != 3 {
            self.playback_clock = None;
            return;
        }
        // A fresh input can report zero until its first decoded timestamp.
        // Within a run its source clock is monotonic, including across splits.
        let now = Instant::now();
        let clock = self
            .playback_clock
            .get_or_insert_with(|| PlaybackClock::new(time, now, self.rate));
        let time = clock
            .position(time, now, self.rate)
            .max(self.cursor)
            .min(self.timeline.clips()[last].end - 1);
        let mut i = self.timeline.selected();
        while i < last && time >= self.timeline.clips()[i].end {
            i += 1;
        }
        self.timeline.select(i);
        if time != self.cursor {
            self.cursor = time;
            self.dirty = true;
        }
    }
    fn toggle(&mut self) {
        if self.path.is_none() {
            self.action(Act::Open);
            return;
        }
        self.win.playback_timer(15);
        if self.edit {
            let Some(c) = self.timeline.clip() else {
                return;
            };
            if self.playing {
                let parked = self.output_time();
                if let Some(e) = &self.engine {
                    e.pause(true);
                }
                self.playing = false;
                self.playback_clock = None;
                self.cursor = self.snap(self.cursor).clamp(c.start, self.last_frame(c));
                self.pointer_time = Some(parked);
                self.request_scrub_frame(true);
                self.dirty = true;
            } else {
                let output = if self.edit_finished {
                    0
                } else {
                    self.output_time()
                };
                let Some((i, start)) = self.timeline.locate(output) else {
                    return;
                };
                self.timeline.select(i);
                self.edit_finished = false;
                if self.edit_run.is_some()
                    && let Some(engine) = &self.engine
                    && matches!(engine.state(), 1..=4)
                {
                    engine.pause(false);
                    self.playing = true;
                    self.pointer_time = None;
                    self.cursor = start;
                    self.playback_clock = None;
                    self.cancel_photo();
                    self.dirty = true;
                } else {
                    self.play_edit_run(start);
                }
            }
            return;
        }
        if let Some(e) = &self.engine {
            self.playback_clock = None;
            if let Some((_, pause)) = &mut self.restart {
                *pause = !*pause;
                self.playing = !*pause;
            } else if self.playing {
                e.pause(true);
                self.playing = false;
            } else if matches!(e.state(), 5 | 6) {
                self.start_file();
            } else {
                e.pause(false);
                self.playing = true;
            }
        } else {
            // Preserve Space while the engine is loading the initial file.
            self.restart = if self.restart.is_none() {
                Some((0, true))
            } else {
                None
            };
        }
        self.dirty = true;
    }
    fn tick(&mut self) {
        self.receive();
        let now = Instant::now();
        if self.pending_seek.is_some_and(|due| now >= due) {
            self.send_seek(now);
        }
        if let Some(e) = &self.engine {
            let state = e.state();
            let mut native =
                (matches!(state, 3 | 4) || (self.native_video && state == 2)) && e.has_video();
            if native && self.opening_picture.is_some() && state == 3 {
                // The D3D child can exist briefly before the first present.
                // Keep the decoded still across the first two display refreshes.
                let ready = self
                    .opening_handoff
                    .get_or_insert(now + Duration::from_millis(32));
                native = now >= *ready;
            }
            if self.native_video != native {
                self.native_video = native;
                if !native {
                    self.applied_video_crop = None;
                }
                self.dirty = true;
            }
            if let Some((t, pause)) = self.restart {
                if matches!(state, 3 | 4) {
                    if t != 0 || e.time() > 100_000 {
                        e.seek(t);
                    }
                    e.pause(pause);
                    self.playing = !pause;
                    self.restart = None;
                    self.native_grace = now + Duration::from_millis(220);
                }
            }
            if self.source.is_none() {
                self.duration = self.duration.max(e.length());
            }
            if !self.playing && state == 3 && self.restart.is_none() {
                e.pause(true);
            } else if (!self.edit || self.edit_run.is_some()) && self.playing && state == 4 {
                e.pause(false);
            }
            if state == 7 && self.path.is_some() {
                if !self.software {
                    self.software = true;
                    if self.edit_run.is_some() && self.playing {
                        self.play_edit_run(self.cursor);
                    } else {
                        self.start_file();
                    }
                } else {
                    self.playing = false;
                    self.edit_run = None;
                    self.status = "영상을 재생할 수 없습니다.".into();
                }
            } else if let Some(last) = self.edit_run
                && self.playing
            {
                let time = e.time();
                self.update_edit_playback(state, time, last);
            } else if !self.edit
                && self.playing
                && self.pending_seek.is_none()
                && self.restart.is_none()
                && now >= self.native_grace
                && self.drag.is_none()
                && matches!(state, 3 | 6)
            {
                if state == 6 {
                    self.cursor = self.duration;
                    self.playing = false;
                    self.dirty = true;
                } else {
                    let sample = e.time();
                    let clock = self
                        .playback_clock
                        .get_or_insert_with(|| PlaybackClock::new(sample, now, self.rate));
                    let t = clock.position(sample, now, self.rate);
                    self.cursor = if self.duration > 0 {
                        t.min(self.duration)
                    } else {
                        t
                    };
                }
                if !self.hide && self.last_draw.elapsed() >= Duration::from_millis(80) {
                    self.dirty = true;
                }
            }
        }
        if self.native_video {
            self.apply_video_view();
        }
        if self.native_video || !self.status.is_empty() {
            self.clear_opening_picture();
        }
        self.win.playback_timer(
            if self.pending_seek.is_some()
                || self.restart.is_some()
                || (self.playing && (self.edit || !self.native_video))
            {
                15
            } else if self.playing || self.full || self.edit {
                30
            } else {
                150
            },
        );
        if self.edit {
            if self.playing
                && !self.native_video
                && self.preview_job.is_none()
                && self.want_preview.is_none()
                && (self.preview.is_none() || self.preview_time.abs_diff(self.cursor) >= 80_000)
            {
                self.want_preview = Some(self.snap(self.cursor));
            }
            self.start_preview();
            self.update_thumbnails();
            self.prefetch_preview();
        }
        if self.full {
            self.update_fullscreen_controls(now, Window::screen_cursor());
        }
    }
    fn update_fullscreen_controls(&mut self, now: Instant, cursor: Option<(i32, i32)>) {
        if cursor.is_some() && cursor != self.last_mouse {
            self.last_mouse = cursor;
            self.activity = now;
        }
        let hide = !self.edit
            && self.drag.is_none()
            && self.typing.is_none()
            && now.saturating_duration_since(self.activity) >= Duration::from_secs(2);
        if self.hide != hide {
            self.hide = hide;
            self.dirty = true;
        }
    }
    fn resize_preview(&mut self) {
        let physical = |n: i32| ((i64::from(n) * i64::from(self.win.dpi) + 48) / 96).max(2) as i32;
        let size = (physical(self.video.w), physical(self.video.h));
        if size == self.preview_size {
            return;
        }
        self.cancel_photo();
        self.sharp_frames.clear();
        self.prefetched.clear();
        self.preview_size = size;
        if !self.playing {
            self.want_preview = Some(self.cursor);
        }
    }
    fn request_scrub_frame(&mut self, finalize: bool) {
        let t = self.cursor;
        if let Some(image) = self.sharp_frames.get(&t) {
            self.preview = Some(image.clone());
            self.preview_time = t;
            self.want_preview = None;
            return;
        }
        if let Some(clip) = self.timeline.clip()
            && let Some((at, image)) = Self::nearby_frame(&self.sharp_frames, t, clip)
            && (self.preview.is_none() || at == t || at.abs_diff(t) < self.preview_time.abs_diff(t))
        {
            self.preview = Some(image.clone());
            self.preview_time = at;
        }
        if finalize
            && self
                .preview_job
                .as_ref()
                .is_some_and(|work| !(work.first..=work.last).contains(&t))
        {
            self.cancel_photo();
        }
        self.want_preview = Some(t);
        self.start_preview();
    }
    fn start_preview(&mut self) {
        let Some(t) = self.want_preview else { return };
        if let Some(image) = self.sharp_frames.get(&t) {
            self.preview = Some(image.clone());
            self.preview_time = t;
            self.want_preview = None;
            return;
        }
        if let Some(work) = &self.preview_job {
            if (!work.background && !work.delivered) || (work.first..=work.last).contains(&t) {
                return;
            }
            self.cancel_photo();
        }
        self.launch_preview(t, false);
    }
    fn prefetch_preview(&mut self) {
        if self.playing
            || self.drag.is_some()
            || self.export.is_some()
            || self.frames.is_empty()
            || self.want_preview.is_some()
            || self.preview_job.is_some()
            || self.activity.elapsed() < Duration::from_millis(200)
            || self.preview.is_none()
            || self
                .needed
                .iter()
                .any(|t| !self.tiles.contains_key(t) && !self.miss.contains(t))
        {
            return;
        }
        // Reserve most memory for motion around the pointer. Spread a few
        // panel-resolution frames over the visible strip for distant jumps.
        let (w, h) = self.preview_size;
        let anchors = (32 * 1024 * 1024 / (w as usize * h as usize * 4).max(1)).clamp(1, 12);
        let stride = self.needed.len().div_ceil(anchors).max(1);
        let target = self
            .needed
            .iter()
            .step_by(stride)
            .copied()
            .filter(|t| !self.sharp_frames.contains_key(t) && !self.prefetched.contains(t))
            .max_by_key(|&t| {
                let before = self.sharp_frames.range(..=t).next_back();
                let after = self.sharp_frames.range(t..).next();
                [before, after]
                    .into_iter()
                    .flatten()
                    .map(|(p, _)| p.abs_diff(t))
                    .min()
                    .unwrap_or(u64::MAX)
            });
        if let Some(t) = target {
            self.prefetched.insert(t);
            self.launch_preview(t, true);
        }
    }
    fn launch_preview(&mut self, t: i64, background: bool) {
        let size = self.preview_size;
        let Some(src) = self.source.clone() else {
            return;
        };
        if size.0 < 2 || size.1 < 2 {
            return;
        }
        let Ok(job) = Job::new().map(Arc::new) else {
            return;
        };
        let mut times = vec![t];
        if let Ok(i) = self.frames.binary_search(&t) {
            // A bounded read-ahead covers frame stepping without reopening the GOP.
            let frame_bytes = size.0 as usize * size.1 as usize * 4;
            let count = (18 * 1024 * 1024 / frame_bytes).clamp(2, 16);
            let count = if background { count.min(6) } else { count };
            let first = if !background && self.scrub_backwards {
                i.saturating_sub((count / 2).min(4))
            } else {
                i
            };
            times = self.frames[first..(first + count).min(self.frames.len())].to_vec();
        }
        self.want_preview = None;
        self.serial += 1;
        self.preview_job = Some(PreviewJob {
            first: times[0],
            last: *times.last().unwrap(),
            delivered: false,
            background,
            job: job.clone(),
        });
        let (g, n) = (self.generation, self.serial);
        let tx = self.tx.clone();
        spawn(move || {
            let mut got_target = false;
            let _ = src.picture_span(&times, size, &job, |at, picture| {
                got_target |= at == t;
                let _ = tx.send(Msg::Photo(g, n, at, picture));
            });
            if !got_target
                && times.len() > 1
                && let Ok(p) = src.picture(t, size.0, size.1, &job)
            {
                let _ = tx.send(Msg::Photo(g, n, t, p));
            }
            let _ = tx.send(Msg::PhotosDone(g, n));
        });
    }
    fn cancel_thumbnails(&mut self) {
        for work in self.thumbnail_jobs.drain(..) {
            work.job.cancel();
        }
    }
    fn update_thumbnails(&mut self) {
        let visible_missing = self
            .needed
            .iter()
            .any(|t| !self.tiles.contains_key(t) && !self.miss.contains(t));
        if visible_missing
            && self.want_preview.is_none()
            && self
                .preview_job
                .as_ref()
                .is_some_and(|work| work.background && !self.needed.contains(&work.first))
        {
            self.cancel_photo();
        }
        self.prefetched.retain(|t| self.needed.contains(t));
        self.thumbnail_jobs.retain(|work| {
            let visible = work.targets.iter().any(|t| {
                self.needed.contains(t) || (!visible_missing && self.overscan.contains(t))
            });
            if !visible {
                work.job.cancel();
            }
            visible
        });
        let workers = if visible_missing { 2 } else { 1 };
        if self.thumbnail_jobs.len() >= workers || self.source.is_none() {
            return;
        }
        let demand = if visible_missing {
            &self.needed
        } else {
            &self.overscan
        };
        let mut missing: Vec<_> = demand
            .iter()
            .copied()
            .filter(|t| {
                !self.tiles.contains_key(t)
                    && !self.miss.contains(t)
                    && !self
                        .thumbnail_jobs
                        .iter()
                        .any(|work| work.targets.contains(t))
            })
            .collect();
        missing.sort_unstable();
        missing.dedup();
        let focus = if (self.pan..=self.pan + self.visible()).contains(&self.output_time()) {
            self.cursor
        } else {
            self.timeline
                .locate(self.pan + self.visible() / 2)
                .map_or(self.cursor, |(_, s)| s)
        };
        while self.thumbnail_jobs.len() < workers && !missing.is_empty() {
            let near = missing
                .iter()
                .enumerate()
                .min_by_key(|(_, t)| t.abs_diff(focus))
                .unwrap()
                .0;
            let begin = if let Ok(i) = self.frames.binary_search(&missing[near]) {
                let earliest = self.frames[i.saturating_sub(35)].max(missing[near] - 2 * SECOND);
                missing.partition_point(|&t| t < earliest)
            } else {
                near
            };
            let first = missing[begin];
            let mut count = 1;
            let mut samples = vec![first];
            if let Ok(start) = self.frames.binary_search(&first) {
                // Decode a short continuous span just once. Its intermediate
                // frames also serve closer zoom levels without another seek.
                let mut end = start;
                for &t in &missing[begin + 1..] {
                    let Ok(i) = self.frames.binary_search(&t) else {
                        break;
                    };
                    if i - start >= 36 || t - first > 2 * SECOND {
                        break;
                    }
                    count += 1;
                    end = i;
                }
                // Fill the small gap before the next batch while the decoder
                // is already positioned here. Later zooms can reuse these frames.
                if count > 1 {
                    let next = missing.get(begin + count).map_or(self.frames.len(), |t| {
                        self.frames.partition_point(|p| p < t)
                    });
                    let limit = next.min(start + 36).min(end + 13);
                    while end + 1 < limit && self.frames[end + 1] - first <= 2 * SECOND {
                        end += 1;
                    }
                }
                samples = self.frames[start..=end].to_vec();
            }
            let targets: Vec<_> = missing.drain(begin..begin + count).collect();
            let Ok(job) = Job::new().map(Arc::new) else {
                return;
            };
            let id = self.next_thumbnail_id;
            self.next_thumbnail_id += 1;
            self.thumbnail_jobs.push(ThumbnailJob {
                id,
                targets: targets.clone(),
                job: job.clone(),
            });
            let src = self.source.as_ref().unwrap().clone();
            let tx = self.tx.clone();
            let generation = self.generation;
            spawn(move || {
                let mut pending = targets;
                let _ = src.picture_span(&samples, (144, 80), &job, |time, picture| {
                    pending.retain(|&t| t != time);
                    let _ = tx.send(Msg::Thumbnail(generation, id, time, picture));
                });
                let mut failed = Vec::new();
                for t in pending {
                    // Inputs with missing PTS can still be sought individually.
                    if samples.len() > 1
                        && let Ok(p) = src.picture(t, 144, 80, &job)
                    {
                        let _ = tx.send(Msg::Thumbnail(generation, id, t, p));
                    } else {
                        failed.push(t);
                    }
                }
                let _ = tx.send(Msg::ThumbnailsDone(generation, id, failed));
            });
        }
    }
    fn nearby_frame<T>(tiles: &BTreeMap<i64, T>, t: i64, c: Clip) -> Option<(i64, &T)> {
        let t = t.clamp(c.start, c.end - 1);
        let before = tiles.range(c.start..=t).next_back();
        let after = tiles.range(t..c.end).next();
        [before, after]
            .into_iter()
            .flatten()
            .min_by_key(|(p, _)| p.abs_diff(t))
            .map(|(&p, image)| (p, image))
    }
    fn current_text(&self, a: Act) -> String {
        match a {
            Act::Speed => format!("{:.1}", self.rate as f64 / 10.),
            Act::Jump => format!("{:.1}", self.jump as f64 / 10.),
            Act::Start => self
                .timeline
                .clip()
                .map(|c| clock(c.start))
                .unwrap_or_default(),
            Act::End => self
                .timeline
                .clip()
                .map(|c| clock(c.end))
                .unwrap_or_default(),
            _ => String::new(),
        }
    }
    fn commit(&mut self) {
        if let Some(i) = self.typing.take() {
            if i.fresh {
                return;
            }
            match i.field {
                Act::Speed | Act::Jump => {
                    if let Ok(v) = i.text.parse::<f64>() {
                        if v.is_finite() {
                            let n = (v * 10.).round() as i32;
                            if i.field == Act::Speed {
                                self.rate = n.clamp(1, 20);
                                if let Some(e) = &self.engine {
                                    e.rate(self.rate);
                                }
                            } else {
                                self.jump = n.clamp(1, 100);
                            }
                        }
                    }
                }
                a => {
                    if let Some(t) = parse_time(&i.text) {
                        self.mark(a, t, false);
                    }
                }
            }
            self.dirty = true;
        }
    }
    fn mark(&mut self, a: Act, t: i64, include: bool) {
        if self.frames.is_empty() {
            return;
        }
        if let Some(mut c) = self.timeline.clip() {
            if a == Act::Start {
                c.start = self.snap(t).min(self.last_frame(c));
            } else {
                let at_end = t >= self.duration;
                let t = self.snap(t);
                let next = |at| {
                    self.frames
                        .get(self.frames.partition_point(|&n| n <= at))
                        .copied()
                        .unwrap_or(self.duration)
                };
                c.end = if include {
                    next(t)
                } else if at_end {
                    self.duration
                } else {
                    t
                };
                c.end = c.end.max(next(c.start));
            }
            self.timeline.trim(c);
            self.seek(
                if a == Act::Start {
                    c.start
                } else {
                    self.last_frame(c)
                },
                true,
            );
        }
    }
    fn reset_selection(&mut self) {
        if let Some(c) = self.timeline.clip() {
            self.seek(c.start, true);
        } else {
            self.edit_run = None;
            self.pointer_time = None;
            self.edit_finished = false;
            self.restart = None;
            self.cancel_photo();
            self.playing = false;
            if let Some(e) = &self.engine {
                e.pause(true);
            }
            self.cursor = 0;
        }
        self.clamp_pan();
    }
    fn ready(&self) -> bool {
        !self.frames.is_empty() && self.export.is_none()
    }
    fn action(&mut self, a: Act) {
        self.dirty = true;
        if self.export.is_some() {
            if a == Act::Export {
                self.export.as_ref().unwrap().cancel();
                self.status = "내보내기 취소 중…".into();
            }
            return;
        }
        match a {
            Act::Open => {
                if let Some(p) = self.win.dialog(false) {
                    self.open(p);
                }
            }
            Act::Help => message(
                self.win.hwnd,
                concat!(
                    "현재 버전  V",
                    env!("HEVC_DISPLAY_VERSION"),
                    "\n\n",
                    "Space  재생 / 일시정지      F11  전체화면\n",
                    "Ctrl+O  열기      Ctrl+E  편집 화면\n",
                    "← →  설정 간격 이동      Ctrl+← →  1초 이동\n",
                    "영상 위 휠  음량 5%      속도·이동 값 위 휠  0.1\n",
                    "영상 위 Ctrl+휠  확대·축소      Ctrl+0  원래 크기\n\n",
                    "편집에서 ← → 는 한 프레임씩 이동합니다.\n",
                    "I / O  시작·끝 지정      S  분할      Delete  삭제\n",
                    "Ctrl+D  복제      Ctrl+Z / Y  실행 취소 / 다시 실행\n",
                    "Ctrl+휠  확대      휠  타임라인 이동      Ctrl+S  내보내기",
                ),
            ),
            Act::Edit => {
                if self.path.is_none() {
                    return;
                }
                self.edit = !self.edit;
                self.clear_opening_picture();
                self.drag = None;
                if self.edit {
                    let seeking =
                        self.pending_seek.take().is_some() || Instant::now() < self.native_grace;
                    self.sent_seek = None;
                    self.playback_clock = None;
                    self.playing = false;
                    if self.source.is_none() && self.duration > 0 {
                        self.timeline.reset(self.duration);
                    }
                    if let Some(e) = &self.engine {
                        if !seeking {
                            self.cursor = e.time();
                        }
                        e.pause(true);
                    }
                    self.load_editor();
                    if self.source.is_some() {
                        if let Some(c) = self.timeline.clip() {
                            self.seek(self.cursor.clamp(c.start, self.last_frame(c)), true);
                        }
                    }
                } else {
                    let resume = self.playing;
                    let t = self
                        .timeline
                        .locate(self.output_time())
                        .map_or(self.cursor, |(_, source)| source);
                    self.cancel_thumbnails();
                    self.cancel_photo();
                    self.preview = None;
                    if self.bounded_input {
                        self.start_file();
                        self.restart = Some((t, !resume));
                    } else if !resume {
                        self.seek(t, true);
                    }
                }
            }
            Act::Full => {
                self.full = !self.full;
                self.hide = false;
                self.activity = Instant::now();
                self.win.fullscreen(self.full);
                self.last_mouse = Window::screen_cursor();
            }
            Act::Play => self.toggle(),
            Act::Back | Act::Forward => self.seek(
                self.cursor + if a == Act::Back { -1 } else { 1 } * self.jump as i64 * 100_000,
                true,
            ),
            Act::Volume => {
                if self.volume == 0 {
                    self.volume = self.unmute.max(5);
                } else {
                    self.unmute = self.volume;
                    self.volume = 0;
                }
                self.apply_volume();
            }
            Act::Speed | Act::Jump | Act::Start | Act::End => {
                if matches!(a, Act::Start | Act::End) && !self.ready() {
                    return;
                }
                self.typing = Some(Input {
                    field: a,
                    text: self.current_text(a),
                    fresh: true,
                });
            }
            Act::Inspector => self.inspector = !self.inspector,
            Act::VideoZoomReset => self.reset_video_zoom(),
            Act::Fit | Act::Plus | Act::Minus => self.zoom_at(
                if a == Act::Fit {
                    1.
                } else {
                    self.zoom * if a == Act::Plus { 2. } else { 0.5 }
                },
                self.output_time(),
            ),
            Act::Export if self.ready() && self.timeline.total() > 0 => {
                if let (Some(dest), Some(src), Ok(job)) =
                    (self.win.dialog(true), self.source.clone(), Job::new())
                {
                    self.seek(self.cursor, true);
                    self.status = "MP4 내보내는 중…".into();
                    let j = Arc::new(job);
                    self.export = Some(j.clone());
                    let clips = self.timeline.clips().to_vec();
                    let tx = self.tx.clone();
                    spawn(move || {
                        let r = src.export(&clips, &dest, &j, |n, m| {
                            let _ = tx.send(Msg::Progress(n, m));
                        });
                        let _ = tx.send(Msg::Export(r));
                    });
                }
            }
            _ if !self.ready() => {}
            Act::Prev => self.step(-1),
            Act::Next => self.step(1),
            Act::Split => {
                if let Some(cut) = self.split_point() {
                    self.timeline.split(cut);
                    self.seek(cut, true);
                }
            }
            Act::Dup => {
                if let Some(c) = self.timeline.clip() {
                    self.timeline.add(c);
                    self.reset_selection();
                }
            }
            Act::Add => {
                self.timeline.add(Clip {
                    start: 0,
                    end: self.duration,
                });
                self.reset_selection();
            }
            Act::Del => {
                self.timeline.remove();
                self.reset_selection();
            }
            Act::Undo => {
                self.timeline.undo();
                self.reset_selection();
            }
            Act::Redo => {
                self.timeline.redo();
                self.reset_selection();
            }
            _ => {}
        }
    }
    fn visible(&self) -> i64 {
        ((self.timeline.total().max(1) as f64 / self.zoom).ceil() as i64).max(1)
    }
    fn video_zoom(&self) -> f64 {
        self.video_zoom_pct as f64 / 100.
    }
    fn video_source_size(&self) -> Option<(u32, u32)> {
        self.engine
            .as_ref()
            .and_then(Engine::video_size)
            .or_else(|| {
                self.source
                    .as_ref()
                    .filter(|s| s.width > 0 && s.height > 0)
                    .map(|s| (s.width as u32, s.height as u32))
            })
            .or_else(|| {
                self.preview
                    .as_deref()
                    .or(self.opening_picture.as_ref())
                    .filter(|p| p.w > 0 && p.h > 0)
                    .map(|p| (p.w as u32, p.h as u32))
            })
    }
    // Returns (vis_w, vis_h, disp_x, disp_y, disp_w, disp_h) for a given zoom factor
    // in logical viewport coordinates while preserving the source aspect ratio.
    fn video_view_metrics(&self, z: f64, src: (u32, u32)) -> (f64, f64, f64, f64, f64, f64) {
        let vp = self.video;
        let vw = vp.w.max(1) as f64;
        let vh = vp.h.max(1) as f64;
        let sw = src.0.max(1) as f64;
        let sh = src.1.max(1) as f64;
        let fit = (vw / sw).min(vh / sh);
        let vis_w = (vw / (sw * fit * z)).min(1.);
        let vis_h = (vh / (sh * fit * z)).min(1.);
        let disp_w = (sw * fit * z).min(vw);
        let disp_h = (sh * fit * z).min(vh);
        let disp_x = vp.x as f64 + (vw - disp_w) * 0.5;
        let disp_y = vp.y as f64 + (vh - disp_h) * 0.5;
        (vis_w, vis_h, disp_x, disp_y, disp_w, disp_h)
    }
    fn clamp_video_focus(&mut self) {
        if self.video_zoom_pct <= 100 {
            self.video_focus = (0.5, 0.5);
            return;
        }
        let src = self
            .video_source_size()
            .unwrap_or((self.video.w.max(1) as u32, self.video.h.max(1) as u32));
        let (vis_w, vis_h, ..) = self.video_view_metrics(self.video_zoom(), src);
        self.video_focus.0 = self.video_focus.0.clamp(vis_w * 0.5, 1. - vis_w * 0.5);
        self.video_focus.1 = self.video_focus.1.clamp(vis_h * 0.5, 1. - vis_h * 0.5);
    }
    pub(super) fn video_still_rect(&self, pw: i32, ph: i32) -> Rect {
        let vp = self.video;
        if vp.w <= 0 || vp.h <= 0 || pw <= 0 || ph <= 0 {
            return vp;
        }
        let fit = (vp.w as f64 / pw as f64).min(vp.h as f64 / ph as f64);
        let z = self.video_zoom();
        let rw = pw as f64 * fit * z;
        let rh = ph as f64 * fit * z;
        let (vis_w, vis_h, disp_x, disp_y, disp_w, disp_h) =
            self.video_view_metrics(z, (pw as u32, ph as u32));
        let fx = self.video_focus.0.clamp(vis_w * 0.5, 1. - vis_w * 0.5);
        let fy = self.video_focus.1.clamp(vis_h * 0.5, 1. - vis_h * 0.5);
        let x = disp_x + disp_w * 0.5 - fx * rw;
        let y = disp_y + disp_h * 0.5 - fy * rh;
        Rect::new(
            x.round() as i32,
            y.round() as i32,
            rw.round().max(1.) as i32,
            rh.round().max(1.) as i32,
        )
    }
    pub(super) fn apply_video_view(&mut self) {
        if !self.native_video {
            return;
        }
        let Some(engine) = &self.engine else {
            return;
        };
        let crop = if self.video_zoom_pct <= 100 {
            None
        } else {
            let Some((src_w, src_h)) = self.video_source_size() else {
                return;
            };
            let z = self.video_zoom();
            let (vis_w, vis_h, ..) = self.video_view_metrics(z, (src_w, src_h));
            let fx = self.video_focus.0.clamp(vis_w * 0.5, 1. - vis_w * 0.5);
            let fy = self.video_focus.1.clamp(vis_h * 0.5, 1. - vis_h * 0.5);
            let cw = ((vis_w * src_w as f64).round() as u32).clamp(2, src_w);
            let ch = ((vis_h * src_h as f64).round() as u32).clamp(2, src_h);
            let cx = ((fx * src_w as f64 - cw as f64 * 0.5).round() as i64)
                .clamp(0, (src_w - cw) as i64) as u32;
            let cy = ((fy * src_h as f64 - ch as f64 * 0.5).round() as i64)
                .clamp(0, (src_h - ch) as i64) as u32;
            let right = src_w - cx - cw;
            let bottom = src_h - cy - ch;
            // VLC 3.x interprets "%ux%u+%u+%u" as right x bottom + left + top,
            // whereas "%u+%u+%u+%u" unambiguously crops left, top, right, bottom borders.
            Some(format!("{cx}+{cy}+{right}+{bottom}"))
        };
        if self.applied_video_crop.as_ref() == Some(&crop) {
            return;
        }
        engine.set_crop(crop.as_deref());
        self.applied_video_crop = Some(crop);
    }
    fn reset_video_zoom(&mut self) {
        self.video_zoom_pct = 100;
        self.video_focus = (0.5, 0.5);
        self.apply_video_view();
        self.dirty = true;
    }
    fn step_video_zoom(&mut self, steps: i32, mx: i32, my: i32) {
        let cur_idx = VIDEO_ZOOM_STEPS
            .iter()
            .position(|&p| p == self.video_zoom_pct)
            .unwrap_or(0) as i32;
        let next_idx = (cur_idx + steps).clamp(0, VIDEO_ZOOM_STEPS.len() as i32 - 1) as usize;
        let next_pct = VIDEO_ZOOM_STEPS[next_idx];
        if next_pct == self.video_zoom_pct {
            return;
        }
        let old_z = self.video_zoom();
        let new_z = next_pct as f64 / 100.;
        if self.video.w > 0 && self.video.h > 0 && next_pct > 100 {
            let src = self
                .video_source_size()
                .unwrap_or((self.video.w as u32, self.video.h as u32));
            let (vis_w_old, vis_h_old, dx_old, dy_old, dw_old, dh_old) =
                self.video_view_metrics(old_z, src);
            let rx_old = ((mx as f64 - dx_old) / dw_old).clamp(0., 1.);
            let ry_old = ((my as f64 - dy_old) / dh_old).clamp(0., 1.);
            let img_x = (self.video_focus.0 - vis_w_old * 0.5) + rx_old * vis_w_old;
            let img_y = (self.video_focus.1 - vis_h_old * 0.5) + ry_old * vis_h_old;
            let (vis_w_new, vis_h_new, dx_new, dy_new, dw_new, dh_new) =
                self.video_view_metrics(new_z, src);
            let rx_new = ((mx as f64 - dx_new) / dw_new).clamp(0., 1.);
            let ry_new = ((my as f64 - dy_new) / dh_new).clamp(0., 1.);
            self.video_focus = (
                img_x + (0.5 - rx_new) * vis_w_new,
                img_y + (0.5 - ry_new) * vis_h_new,
            );
        }
        self.video_zoom_pct = next_pct;
        self.clamp_video_focus();
        self.apply_video_view();
        self.dirty = true;
    }
    fn clamp_pan(&mut self) {
        self.pan = self
            .pan
            .clamp(0, (self.timeline.total() - self.visible()).max(0));
    }
    fn zoom_at(&mut self, zoom: f64, anchor: i64) {
        let old = self.visible();
        let ratio = ((anchor - self.pan) as f64 / old as f64).clamp(0., 1.);
        let max = (self.timeline.total() as f64
            / (1e6 / self.source.as_ref().map(|s| s.fps).unwrap_or(30.))
            * 100.
            / self.track.w.max(1) as f64)
            .max(1.);
        self.zoom = zoom.clamp(1., max);
        self.pan = anchor - (self.visible() as f64 * ratio) as i64;
        self.clamp_pan();
        self.dirty = true;
    }
    fn output_at(&self, x: i32) -> i64 {
        let width = (self.track.w - 1).max(1);
        let dx = (x - self.track.x).clamp(0, width);
        let time = self.pan + (dx as f64 * self.visible() as f64 / width as f64).round() as i64;
        // A boundary can fall between pixels. Its painted column belongs to
        // that actual cut, including after a zoom or a clip reorder.
        let Some((i, _)) = self.timeline.locate(time) else {
            return time;
        };
        let start = self.timeline.offset(i);
        [start, start + self.timeline.clips()[i].len()]
            .into_iter()
            .filter(|&edge| {
                (self.pan..=self.pan + self.visible()).contains(&edge)
                    && self.x_at(edge) == self.track.x + dx
            })
            .min_by_key(|&edge| edge.abs_diff(time))
            .unwrap_or(time)
    }
    fn x_at(&self, t: i64) -> i32 {
        self.track.x
            + (((t - self.pan) as f64 / self.visible() as f64 * (self.track.w - 1).max(1) as f64)
                .round()
                .clamp(-1e9, 1e9) as i32)
    }
    fn hit(&self, x: i32, y: i32) -> Option<Act> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| r.has(x, y))
            .map(|(_, a)| *a)
    }
    fn drag_to(&mut self, x: i32, y: i32, done: bool) {
        let Some(d) = self.drag else { return };
        match d {
            Drag::Seek => {
                let ratio =
                    ((x - self.seekbar.x) as f64 / self.seekbar.w.max(1) as f64).clamp(0., 1.);
                self.seek((ratio * self.duration as f64) as i64, done);
            }
            Drag::Ruler => self.output_seek(self.output_at(x), done),
            Drag::Pan { i, origin } => {
                self.pan = origin
                    + ((x - i) as f64 / self.scroll.w.max(1) as f64 * self.timeline.total() as f64)
                        as i64;
                self.clamp_pan();
            }
            Drag::Clip {
                idx,
                x: start,
                edge,
                original,
                scale,
                moved,
            } => {
                let moved = moved || (x - start).abs() > 4;
                if let Some(Drag::Clip { moved: active, .. }) = &mut self.drag {
                    *active = moved;
                }
                if !moved {
                    self.output_seek(self.output_at(x), done);
                    return;
                }
                if edge != 0 {
                    self.timeline.select(idx);
                    let delta = ((x - start) as f64 * scale) as i64;
                    let mut clip = original;
                    if edge < 0 {
                        clip.start = self
                            .snap((clip.start + delta).max(0))
                            .min(self.last_frame(original));
                    } else {
                        let v = clip.end + delta;
                        let next = self
                            .frames
                            .get(self.frames.partition_point(|&p| p <= clip.start))
                            .copied()
                            .unwrap_or(self.duration);
                        clip.end = if v >= self.duration {
                            self.duration
                        } else {
                            self.snap(v)
                        }
                        .clamp(next, self.duration);
                    }
                    self.trim = Some(clip);
                    self.seek(
                        if edge < 0 {
                            clip.start
                        } else {
                            self.last_frame(clip)
                        },
                        done,
                    );
                    if done {
                        self.timeline.select(idx);
                        self.timeline.trim(clip);
                        self.trim = None;
                        self.clamp_pan();
                    }
                } else if done && let Some((i, _)) = self.timeline.locate(self.output_at(x)) {
                    self.timeline.select(idx);
                    self.timeline.reorder(i);
                    self.reset_selection();
                }
            }
            Drag::Media => {}
            Drag::Video {
                x: sx,
                y: sy,
                origin,
                moved,
            } => {
                let moved = moved || (x - sx).abs() > 4 || (y - sy).abs() > 4;
                if let Some(Drag::Video { moved: active, .. }) = &mut self.drag {
                    *active = moved;
                }
                if moved && self.video.w > 0 && self.video.h > 0 {
                    let src = self
                        .video_source_size()
                        .unwrap_or((self.video.w as u32, self.video.h as u32));
                    let (vis_w, vis_h, _, _, disp_w, disp_h) =
                        self.video_view_metrics(self.video_zoom(), src);
                    self.video_focus = (
                        origin.0 - ((x - sx) as f64 / disp_w) * vis_w,
                        origin.1 - ((y - sy) as f64 / disp_h) * vis_h,
                    );
                    self.clamp_video_focus();
                    self.apply_video_view();
                } else if done && !moved {
                    self.action(Act::Play);
                }
            }
        };
        self.dirty = true;
    }
    fn key(&mut self, k: u32, control: bool, shift: bool) {
        if self.typing.is_some() {
            if k == VK_RETURN as u32 {
                self.commit();
            } else if k == VK_ESCAPE as u32 {
                self.typing = None;
            }
            self.dirty = true;
            return;
        }
        if self.export.is_some() {
            return;
        }
        let a = match (k as u16, control) {
            (VK_F1, _) => Act::Help,
            (VK_F11, _) => Act::Full,
            (VK_ESCAPE, _) if self.full => Act::Full,
            (VK_SPACE, _) => Act::Play,
            (79, true) => Act::Open,
            (69, true) => Act::Edit,
            (48 | VK_NUMPAD0, true) => Act::VideoZoomReset,
            (83, true) if self.edit => Act::Export,
            (90, true) if self.edit => {
                if shift {
                    Act::Redo
                } else {
                    Act::Undo
                }
            }
            (89, true) if self.edit => Act::Redo,
            (68, true) if self.edit => Act::Dup,
            (VK_DELETE, _) if self.edit => Act::Del,
            (83, false) if self.edit => Act::Split,
            (73 | 79, false) if self.edit && self.ready() => {
                self.mark(
                    if k == 73 { Act::Start } else { Act::End },
                    self.cursor,
                    true,
                );
                return;
            }
            (VK_LEFT | VK_RIGHT, true) => {
                let d = if k == VK_LEFT as u32 { -SECOND } else { SECOND };
                if self.edit {
                    self.output_seek(self.output_time() + d, true);
                } else {
                    self.seek(self.cursor + d, true);
                }
                return;
            }
            (VK_LEFT | VK_OEM_COMMA, false) if self.edit => Act::Prev,
            (VK_RIGHT | VK_OEM_PERIOD, false) if self.edit => Act::Next,
            (VK_LEFT, false) => Act::Back,
            (VK_RIGHT, false) => Act::Forward,
            (77, false) => Act::Volume,
            (VK_UP | VK_DOWN, false) => {
                self.volume = (self.volume + if k == VK_UP as u32 { 5 } else { -5 }).clamp(0, 100);
                self.apply_volume();
                self.dirty = true;
                return;
            }
            _ => return,
        };
        self.action(a);
    }
    fn handle(&mut self, e: Event) {
        match e {
            Event::Tick => self.tick(),
            Event::Paint | Event::Resize => self.dirty = true,
            Event::Close => {
                self.closing = true;
                unsafe {
                    ShowWindow(self.win.hwnd, SW_HIDE);
                }
                if let Some(j) = &self.export {
                    j.cancel();
                }
            }
            Event::Open(p) => self.open(p),
            Event::Key(k, c, s) => self.key(k, c, s),
            Event::Text(c) => {
                if let Some(i) = &mut self.typing {
                    let ch = char::from_u32(c as u32).unwrap_or(' ');
                    if ch == '\u{8}' {
                        if i.fresh {
                            i.text.clear();
                        } else {
                            i.text.pop();
                        }
                        i.fresh = false;
                    } else if (ch.is_ascii_digit() || ".:".contains(ch)) && i.text.len() < 24 {
                        if i.fresh {
                            i.text.clear();
                            i.fresh = false;
                        }
                        i.text.push(ch);
                    }
                    self.dirty = true;
                }
            }
            Event::Double(x, y) => {
                let (lx, ly) = (self.win.logical(x), self.win.logical(y));
                let hit = self.hit(lx, ly);
                if matches!(hit, Some(Act::Clip(_) | Act::Ruler)) {
                    self.handle(Event::Down(x, y));
                } else if hit == Some(Act::Media) {
                    self.action(Act::Add);
                } else if self.video.has(lx, ly) {
                    self.action(Act::Full);
                }
            }
            Event::Move(x, y) => {
                let (x, y) = (self.win.logical(x), self.win.logical(y));
                // Changing the video window's clip region can generate WM_MOUSEMOVE
                // under a stationary pointer. Fullscreen motion is sampled in tick.
                if !self.full || self.edit {
                    self.activity = Instant::now();
                }
                if self.drag.is_some() {
                    self.drag_to(x, y, false);
                }
                let hit = self.hit(x, y);
                if hit != self.hover {
                    self.hover = hit;
                    self.dirty = true;
                }
            }
            Event::Wheel(x, y, d, control) => {
                let (x, y) = (self.win.logical(x), self.win.logical(y));
                self.activity = Instant::now();
                if self.export.is_some() {
                    return;
                }
                let hit = self.hit(x, y);
                if self.thumb_wheel != hit {
                    self.wheel = 0;
                    self.thumb_wheel = hit;
                }
                self.wheel += d;
                let n = self.wheel / 120;
                self.wheel %= 120;
                if n == 0 {
                    return;
                }
                if matches!(hit, Some(Act::Speed | Act::Jump)) {
                    self.typing = None;
                    if hit == Some(Act::Speed) {
                        self.rate = (self.rate + n).clamp(1, 20);
                        if let Some(e) = &self.engine {
                            e.rate(self.rate);
                        }
                    } else {
                        self.jump = (self.jump + n).clamp(1, 100);
                    }
                } else if self.edit && y >= self.track.y - 40 {
                    if control {
                        self.zoom_at(self.zoom * 2f64.powi(n), self.output_at(x));
                    } else {
                        self.pan -= self.visible() * n as i64 / 6;
                        self.clamp_pan();
                    }
                } else if self.video.has(x, y) && control {
                    if self.path.is_some() {
                        self.step_video_zoom(n, x, y);
                    }
                } else if self.video.has(x, y) || hit == Some(Act::Volume) {
                    self.volume = (self.volume + n * 5).clamp(0, 100);
                    self.apply_volume();
                }
                self.dirty = true;
            }
            Event::Down(x, y) => {
                let (x, y) = (self.win.logical(x), self.win.logical(y));
                self.activity = Instant::now();
                self.commit();
                let hit = self.hit(x, y);
                if self.export.is_some() {
                    if hit == Some(Act::Export) {
                        self.action(Act::Export);
                    }
                    return;
                }
                match hit {
                    Some(Act::Seek) => self.drag = Some(Drag::Seek),
                    Some(Act::Ruler) => self.drag = Some(Drag::Ruler),
                    Some(Act::Pan) => {
                        let total = self.timeline.total();
                        let centre = ((x - self.scroll.x) as f64 / self.scroll.w.max(1) as f64
                            * total as f64) as i64;
                        self.pan = centre - self.visible() / 2;
                        self.clamp_pan();
                        self.drag = Some(Drag::Pan {
                            i: x,
                            origin: self.pan,
                        });
                    }
                    Some(Act::Media) => self.drag = Some(Drag::Media),
                    Some(Act::Clip(idx)) => {
                        let Some(&c) = self.timeline.clips().get(idx) else {
                            return;
                        };
                        let start = self.timeline.offset(idx);
                        let left = (x - self.x_at(start)).abs();
                        let right = (x - self.x_at(start + c.len())).abs();
                        let edge = if left <= 6 && left <= right {
                            -1
                        } else if right <= 6 {
                            1
                        } else {
                            0
                        };
                        if self.ready() && (edge != 0 || y >= self.track.y + self.track.h - 22) {
                            self.drag = Some(Drag::Clip {
                                idx,
                                x,
                                edge,
                                original: c,
                                moved: false,
                                scale: self.visible() as f64 / (self.track.w - 1).max(1) as f64,
                            });
                            self.output_seek(self.output_at(x), true);
                        } else {
                            self.drag = Some(Drag::Ruler);
                        }
                    }
                    Some(a) if self.enabled(a) => self.action(a),
                    None if self.video.has(x, y) => {
                        if self.video_zoom_pct > 100 && self.path.is_some() {
                            self.drag = Some(Drag::Video {
                                x,
                                y,
                                origin: self.video_focus,
                                moved: false,
                            });
                        } else {
                            self.action(Act::Play);
                        }
                    }
                    _ => {}
                };
                if matches!(self.drag, Some(Drag::Seek | Drag::Ruler)) {
                    self.drag_to(x, y, false);
                }
                self.dirty = true;
            }
            Event::Up(x, y) => {
                let (x, y) = (self.win.logical(x), self.win.logical(y));
                if matches!(self.drag, Some(Drag::Media)) && self.track.has(x, y) {
                    self.action(Act::Add);
                }
                self.drag_to(x, y, true);
                self.drag = None;
            }
        }
    }
    pub fn run(mut self) {
        self.win.show();
        self.receive();
        self.draw();
        let (base, tx) = (self.base.clone(), self.tx.clone());
        spawn(move || {
            crate::update::watch(base, profile_root(), |ready| {
                let _ = tx.send(Msg::Update(ready));
            });
        });
        while pump() {
            for e in events() {
                self.handle(e);
            }
            if self.closing {
                if self.export.is_none() {
                    break;
                }
                continue;
            }
            if self.dirty {
                self.draw();
            }
        }
        self.commit();
        save_prefs(self.rate, self.jump);
        if let Some(j) = self.index_job.take() {
            j.cancel();
        }
        self.cancel_thumbnails();
        self.cancel_photo();
        self.clear_opening_picture();
        if let Some(ready) = self.update.take() {
            ready.install_on_exit(&self.base);
        }
        std::process::exit(0);
    }
}
