use super::*;
use std::{os::windows::process::CommandExt, process::Command};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, DispatchMessageW, PM_REMOVE, PeekMessageW, TranslateMessage,
};

#[test]
fn settings_survive_both_previous_editions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("HEVCPlayer")).unwrap();
    fs::create_dir(root.join("HEVCPlayerRust")).unwrap();
    assert_eq!(read_profile(root), (10, 50));
    fs::write(
        root.join("HEVCPlayer/settings.json"),
        br#"{"PlaybackRate":1.4,"JumpSeconds":0.7}"#,
    )
    .unwrap();
    assert_eq!(read_profile(root), (14, 7));
    fs::write(
        root.join("HEVCPlayerRust/preferences.json"),
        br#"{"rate":8,"jump":32}"#,
    )
    .unwrap();
    assert_eq!(read_profile(root), (8, 32));
    fs::write(
        root.join("HEVCPlayer/preferences.json"),
        br#"{"rate":15,"jump":43}"#,
    )
    .unwrap();
    assert_eq!(read_profile(root), (15, 43));
}

#[test]
fn playhead_interpolates_sparse_samples_and_holds_on_stall() {
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let mut clock = PlaybackClock::new(2_000_000, now, 10);
    for tick in 1..16 {
        assert_eq!(
            clock.position(2_000_000, at(tick * 16), 10),
            2_000_000 + tick as i64 * 16_000
        );
    }
    assert_eq!(clock.position(2_250_000, at(250), 10), 2_250_000);
    assert_eq!(clock.position(2_250_000, at(300), 20), 2_300_000);
    assert_eq!(clock.position(2_250_000, at(350), 20), 2_400_000);
    let held = clock.position(2_250_000, at(800), 20);
    assert_eq!(clock.position(2_250_000, at(1800), 20), held);
    assert_eq!(clock.position(2_950_000, at(1810), 1), 2_950_000);
    assert_eq!(clock.position(2_950_000, at(1910), 1), 2_960_000);
}

fn until(app: &mut App, what: &str, mut ok: impl FnMut(&App) -> bool) {
    let start = Instant::now();
    while !ok(app) {
        unsafe {
            let mut msg = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        for e in events() {
            if matches!(e, Event::Paint | Event::Resize | Event::Tick) {
                app.handle(e);
            }
        }
        app.tick();
        if app.dirty {
            app.draw();
        }
        assert!(
            start.elapsed() < Duration::from_secs(45),
            "{what}: {} clip={} cursor={} playing={} state={:?} run={:?}",
            app.status,
            app.timeline.selected(),
            app.cursor,
            app.playing,
            app.engine.as_ref().map(Engine::state),
            app.edit_run
        );
        thread::sleep(Duration::from_millis(12));
    }
}
#[test]
#[ignore = "uses the packaged media engines and creates a native video window"]
fn native_player_and_editor() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let base = repo.join("target/publish/HEVCPlayer");
    let mut app = App::new(base.clone(), Some(repo.join(".tools/samples/HEVC_4K.mkv"))).unwrap();
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SW_SHOWNOACTIVATE, ShowWindow};
        ShowWindow(app.win.hwnd, SW_SHOWNOACTIVATE);
    }
    until(&mut app, "4K HEVC playback", |a| {
        a.engine
            .as_ref()
            .is_some_and(|e| e.has_video() && e.time() > 100_000)
    });
    check_player_transport(&mut app);
    check_video_zoom(&mut app);
    check_fullscreen_controls(&mut app);
    app.key(69, true, false);
    until(&mut app, "editor frames and thumbnails", |a| {
        a.ready()
            && a.preview.is_some()
            && a.needed.len() > 3
            && a.needed.iter().all(|k| a.tiles.contains_key(k))
    });
    let initial = app.needed.clone();
    check_filmstrip_refresh(&mut app);
    check_scrub_refresh(&mut app);
    let t = app.cursor;
    check_pointer_edits(&mut app);
    // Moving the playhead must not discard the only decoded picture while the
    // replacement frame is being decoded.
    app.seek(app.frames[6], false);
    assert!(
        app.preview.is_some(),
        "scrubbing discarded the visible frame"
    );
    until(&mut app, "scrub frame arrives before mouse release", |a| {
        a.preview_time == a.cursor
    });
    for idx in 7..17 {
        app.seek(app.frames[idx], false);
        app.tick();
    }
    until(&mut app, "latest scrub position wins", |a| {
        a.preview_time == a.cursor
    });
    app.seek(t, true);
    app.key(VK_RIGHT as u32, false, false);
    assert!(app.cursor > t && app.cursor - t < 100_000);
    app.key(VK_LEFT as u32, false, false);
    assert_eq!(app.cursor, t);
    app.seek(app.frames[8], true);
    app.key(83, false, false);
    assert_eq!(app.timeline.clips().len(), 2);
    app.key(68, true, false);
    assert_eq!(app.timeline.clips().len(), 3);
    app.key(VK_DELETE as u32, false, false);
    assert_eq!(app.timeline.clips().len(), 2);
    app.key(90, true, false);
    assert_eq!(app.timeline.clips().len(), 3);
    app.key(89, true, false);
    assert_eq!(app.timeline.clips().len(), 2);
    app.action(Act::Plus);
    app.draw();
    assert!(
        app.needed.iter().any(|t| !initial.contains(t)),
        "zoom must request intermediate source times"
    );
    let selected = app.timeline.selected();
    let c = app.timeline.clip().unwrap();
    let goal = app.frames[14];
    app.mark(Act::Start, goal, false);
    assert_eq!(app.timeline.clip().unwrap().start, goal);
    app.action(Act::Undo);
    assert_eq!(app.timeline.clips()[selected], c);
    app.action(Act::Full);
    assert!(app.full);
    app.action(Act::Full);
    assert!(!app.full);
    app.open(repo.join(".tools/samples/한글 영상 10bit.mov"));
    until(&mut app, "10-bit Korean path", |a| {
        a.ready() && a.preview.is_some()
    });
    app.action(Act::Edit);
    app.open(repo.join(".tools/samples/AVI_MJPEG.avi"));
    until(&mut app, "AVI playback", |a| {
        a.engine
            .as_ref()
            .is_some_and(|e| e.has_video() && e.time() > 100_000)
    });
    check_cut_playback(&mut app, repo, &base.join("ffmpeg"));
    let _long_fixture = check_distant_scroll(&mut app, repo, &base.join("ffmpeg"));
    check_transport_at_display_scales(&mut app.win);
    app.cancel_photo();
    app.cancel_thumbnails();
    if let Some(j) = app.index_job.take() {
        j.cancel();
    }
    drop(app.engine.take());
    unsafe {
        DestroyWindow(app.win.hwnd);
    }
}

fn check_player_transport(app: &mut App) {
    app.toggle();
    until(app, "pause", |a| a.engine.as_ref().unwrap().state() == 4);
    let first = 600_000;
    app.seek(first, true);
    app.seek(first, true); // Press and release at the same position.
    assert!(app.pending_seek.is_none());
    for t in [2_000_000, 1_000_000, 1_500_000] {
        app.seek(t, true);
    }
    assert_eq!(app.cursor, 1_500_000);
    assert_eq!(app.sent_seek, Some(first));
    until(app, "final paused seek wins", |a| {
        a.pending_seek.is_none()
            && a.sent_seek == Some(1_500_000)
            && a.engine.as_ref().unwrap().time().abs_diff(1_500_000) < 150_000
    });
    assert!(!app.playing);
    app.toggle();
    until(app, "resume from paused seek", |a| {
        a.playing && a.cursor > 1_700_000
    });
    for drag in [false, true] {
        app.seek(app.duration - 900_000, true);
        until(app, "natural EOF", |a| {
            !a.playing && a.engine.as_ref().unwrap().state() == 6
        });
        if drag {
            app.draw();
            let bar = app.seekbar;
            let dpi = app.win.dpi;
            let px = |n: i32| (n as f64 * dpi as f64 / 96.).round() as i32;
            let y = px(bar.y + bar.h / 2);
            let x = px(bar.x + bar.w / 4);
            app.handle(Event::Down(px(bar.x + bar.w / 2), y));
            app.handle(Event::Move(x, y));
            app.handle(Event::Up(x, y));
            assert!(app.cursor.abs_diff(app.duration / 4) < (app.duration / 50) as u64);
        } else {
            app.action(Act::Back);
        }
        let at = app.cursor;
        until(app, "motion after EOF seek", |a| {
            let e = a.engine.as_ref().unwrap();
            a.playing && a.restart.is_none() && e.has_video() && e.state() == 3
                && e.time() > at + 200_000 && e.time() < at + 2_000_000
        });
    }
    app.key(VK_LEFT as u32, true, false);
    let target = app.cursor;
    until(app, "rewind while playing", |a| {
        a.engine.as_ref().unwrap().time().abs_diff(target) < 200_000
    });
    app.toggle();
    app.toggle();
    until(app, "rapid pause and resume", |a| {
        a.engine.as_ref().unwrap().state() == 3 && a.cursor > target + 300_000
    });
}

fn check_video_zoom(app: &mut App) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetParent, GetWindowRect};

    app.draw();
    let vp = app.video;
    let dpi = app.win.dpi;
    let px = |n: i32| (n as f64 * dpi as f64 / 96.).round() as i32;
    let cx = px(vp.x + vp.w / 2);
    let cy = px(vp.y + vp.h / 2);

    assert_eq!(app.video_zoom_pct, 100);
    assert_eq!(app.video_focus, (0.5, 0.5));
    assert!(!app.hits.iter().any(|(_, a)| *a == Act::VideoZoomReset));

    // Plain wheel over video changes volume without zooming.
    let vol = app.volume;
    app.handle(Event::Wheel(cx, cy, -120, false));
    assert_eq!(app.video_zoom_pct, 100);
    assert_eq!(app.volume, (vol - 5).max(0));
    app.handle(Event::Wheel(cx, cy, 120, false));
    assert_eq!(app.volume, vol);

    // Ctrl+wheel up zooms via VLC GPU crop without resizing the native video HWND.
    let mut video_r_before = unsafe { std::mem::zeroed() };
    unsafe {
        GetWindowRect(app.win.video, &mut video_r_before);
    }
    let (src_w, src_h) = app.engine.as_ref().unwrap().video_size().unwrap();
    app.handle(Event::Wheel(cx, cy, 120, true));
    assert_eq!(app.video_zoom_pct, 110);
    app.draw();
    assert!(app.hits.iter().any(|(_, a)| *a == Act::VideoZoomReset));
    let crop_110 = app.applied_video_crop.clone();
    let Some(Some(g)) = &crop_110 else {
        panic!("expected GPU crop geometry, got {crop_110:?}");
    };
    let parts: Vec<u32> = g.split('+').map(|s| s.parse().unwrap()).collect();
    assert_eq!(parts.len(), 4, "expected L+T+R+B crop geometry, got {g}");
    let (left, top, right, bottom) = (parts[0], parts[1], parts[2], parts[3]);
    let cw = src_w - left - right;
    let ch = src_h - top - bottom;
    assert!(cw < src_w && ch <= src_h && cw > 0 && ch > 0);
    unsafe {
        assert_eq!(GetParent(app.win.video), app.win.video_host);
        let mut video_r_after = std::mem::zeroed();
        GetWindowRect(app.win.video, &mut video_r_after);
        assert_eq!(
            (
                video_r_after.left,
                video_r_after.top,
                video_r_after.right,
                video_r_after.bottom
            ),
            (
                video_r_before.left,
                video_r_before.top,
                video_r_before.right,
                video_r_before.bottom
            ),
            "zooming must not resize or move the native video HWND"
        );
    }

    // Pinch-zooming at an off-center cursor shifts focus toward that corner.
    let rx = px(vp.x + vp.w * 3 / 4);
    let ry = px(vp.y + vp.h * 3 / 4);
    app.handle(Event::Wheel(rx, ry, 240, true));
    assert_eq!(app.video_zoom_pct, 140);
    assert!(app.video_focus.0 > 0.5 && app.video_focus.1 > 0.5);

    // Dragging right/down while zoomed moves focus left/up (1:1 image drag) without toggling playback.
    let playing_before = app.playing;
    let focus_before = app.video_focus;
    let crop_before_pan = app.applied_video_crop.clone();
    app.handle(Event::Down(cx, cy));
    app.handle(Event::Move(cx + px(40), cy + px(30)));
    app.handle(Event::Up(cx + px(40), cy + px(30)));
    assert_eq!(app.playing, playing_before);
    assert!(app.video_focus.0 < focus_before.0 && app.video_focus.1 < focus_before.1);
    assert_ne!(app.applied_video_crop, crop_before_pan);

    // Simple click while zoomed still toggles playback.
    app.handle(Event::Down(cx, cy));
    app.handle(Event::Up(cx, cy));
    assert_eq!(app.playing, !playing_before);
    app.handle(Event::Down(cx, cy));
    app.handle(Event::Up(cx, cy));
    assert_eq!(app.playing, playing_before);

    // Ctrl+wheel down steps cleanly back to 100% and clamps there.
    app.handle(Event::Wheel(cx, cy, -600, true));
    assert_eq!(app.video_zoom_pct, 100);
    assert_eq!(app.video_focus, (0.5, 0.5));
    assert_eq!(app.applied_video_crop, Some(None));

    // Zoom in again and verify Ctrl+0 resets back to 100%.
    app.handle(Event::Wheel(cx, cy, 240, true));
    assert_eq!(app.video_zoom_pct, 125);
    app.key(48, true, false);
    app.draw();
    assert_eq!(app.video_zoom_pct, 100);
    assert_eq!(app.video_focus, (0.5, 0.5));
    assert_eq!(app.applied_video_crop, Some(None));
    assert!(!app.hits.iter().any(|(_, a)| *a == Act::VideoZoomReset));
}

fn check_filmstrip_refresh(app: &mut App) {
    app.zoom_at(4., app.duration / 3);
    for (label, pan) in [
        ("zoom", app.pan),
        ("pan", app.duration - app.visible()),
        ("uncached zoom", app.pan),
    ] {
        app.pan = pan;
        if label == "uncached zoom" {
            app.cancel_thumbnails();
            app.tiles.clear();
        }
        let start = Instant::now();
        app.draw();
        let missing: Vec<_> = app
            .needed
            .iter()
            .copied()
            .filter(|t| !app.tiles.contains_key(t))
            .collect();
        if !missing.is_empty() {
            until(app, "first updated filmstrip tile", |a| {
                missing.iter().any(|t| a.tiles.contains_key(t))
            });
        }
        let first = start.elapsed();
        until(app, "visible filmstrip complete", |a| {
            missing.iter().all(|t| a.tiles.contains_key(t))
        });
        eprintln!(
            "4K HEVC {label}: {} requested tiles, first {} ms, complete {} ms",
            missing.len(),
            first.as_millis(),
            start.elapsed().as_millis()
        );
    }
    app.action(Act::Fit);
    app.draw();
}

fn check_scrub_refresh(app: &mut App) {
    let original = app.cursor;
    app.cancel_photo();
    app.sharp_frames.clear();
    app.draw();
    let before = app.canvas.as_ref().unwrap().sampled_pixels(app.video);
    for (label, index) in [("jump", 65usize), ("forward", 66), ("return", 65)] {
        let target = app.frames[index];
        let poisoned = if label == "jump" {
            // A perfectly timed low-res tile must never reach the main monitor.
            app.tiles.insert(
                target,
                Picture {
                    w: 144,
                    h: 80,
                    bytes: [255, 0, 255, 255].repeat(144 * 80),
                },
            )
        } else {
            None
        };
        let start = Instant::now();
        app.output_seek(target, true);
        app.draw();
        if label == "jump" {
            assert_eq!(
                app.canvas.as_ref().unwrap().sampled_pixels(app.video),
                before
            );
            app.tiles.remove(&target);
            if let Some(image) = poisoned {
                app.tiles.insert(target, image);
            }
        }
        if label == "return" {
            assert_eq!(
                app.preview_time, target,
                "cached seek should be synchronous"
            );
        }
        until(app, "sharp scrub frame", |a| {
            a.preview_time == target && a.preview.is_some()
        });
        let p = app.preview.as_ref().unwrap();
        assert_eq!((p.w, p.h), app.preview_size);
        assert_eq!(p.w, ((app.video.w * app.win.dpi + 48) / 96).max(2));
        eprintln!(
            "4K HEVC scrub {label}: {} ms ({}x{})",
            start.elapsed().as_millis(),
            p.w,
            p.h
        );
    }
    let p = app.preview.as_ref().unwrap();
    let reference = app
        .source
        .as_ref()
        .unwrap()
        .picture(app.cursor, p.w, p.h, &Job::new().unwrap())
        .unwrap();
    assert!(
        p.bytes == reference.bytes,
        "cached return displayed a different decoded frame"
    );
    app.seek(original, true);
}

fn check_fullscreen_controls(app: &mut App) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_MOUSEMOVE};

    let check_bar = |app: &mut App, visible| {
        app.draw();
        assert_eq!(!app.hide, visible);
        assert_eq!(
            app.hits.iter().any(|(_, action)| *action == Act::Seek),
            visible
        );
    };
    app.key(VK_F11 as u32, false, false);
    check_bar(app, true);
    let cursor = Some((-410, 325));
    let start = Instant::now() - Duration::from_secs(4);
    app.activity = start;
    app.update_fullscreen_controls(start, cursor);
    app.update_fullscreen_controls(start + Duration::from_millis(1999), cursor);
    check_bar(app, true);
    app.update_fullscreen_controls(start + Duration::from_secs(2), cursor);
    check_bar(app, false);

    // Repaint/clip changes can send client mouse messages while the screen
    // pointer stays in one physical pixel. Also cover a failed cursor read.
    for sample in [cursor, None, cursor] {
        unsafe {
            SendMessageW(app.win.hwnd, WM_MOUSEMOVE, 0, (20 << 16) | 20);
        }
        for event in events() {
            if let Event::Move(_, _) = event {
                app.handle(event);
            }
        }
        app.update_fullscreen_controls(Instant::now(), sample);
        check_bar(app, false);
    }
    let moved = Some((-409, 325));
    let now = Instant::now();
    app.update_fullscreen_controls(now, moved);
    check_bar(app, true);
    app.update_fullscreen_controls(now + Duration::from_secs(2), moved);
    check_bar(app, false);
    app.key(VK_ESCAPE as u32, false, false);
    check_bar(app, true);
}

fn check_distant_scroll(app: &mut App, repo: &Path, tools: &Path) -> tempfile::TempDir {
    let temp = tempfile::tempdir_in(repo.join("target")).unwrap();
    let path = temp.path().join("긴 영상.mp4");
    let out = Command::new(tools.join("ffmpeg.exe"))
        .creation_flags(0x08000000)
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=192x108:r=8:d=150",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-g",
            "240",
            "-sc_threshold",
            "0",
        ])
        .arg(&path)
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.stderr);
    app.open(path);
    app.action(Act::Edit);
    until(app, "long source indexed", |a| {
        a.frames.len() == 1200 && a.preview.is_some()
    });
    app.zoom_at(24., 10 * SECOND);
    for position in [8, 108, 46, 129] {
        app.pan = position * SECOND;
        app.clamp_pan();
        app.draw();
    }
    until(app, "latest viewport and next scroll tiles", |a| {
        !a.overscan.is_empty()
            && a.needed
                .iter()
                .chain(&a.overscan)
                .all(|t| a.tiles.contains_key(t))
    });
    until(
        app,
        "sharp images available across the distant viewport",
        |a| {
            a.needed
                .iter()
                .any(|t| *t >= a.pan && a.sharp_frames.contains_key(t))
        },
    );
    let t = *app
        .needed
        .iter()
        .find(|t| **t >= app.pan && app.sharp_frames.contains_key(t))
        .unwrap();
    app.output_seek(t, true);
    assert_eq!(app.preview_time, t);
    assert_eq!(app.preview.as_ref().unwrap().w, app.preview_size.0);
    temp
}

fn check_pointer_edits(app: &mut App) {
    // Move the tail before the head so source time and output time differ.
    let first_cut = app.frames[8];
    app.seek(first_cut, true);
    app.action(Act::Split);
    app.draw();
    let dpi = app.win.dpi;
    let px = |n: i32| (n as f64 * dpi as f64 / 96.).round() as i32;
    let row = px(app.track.y + app.track.h - 10);
    let from = px(app.x_at((first_cut + app.duration) / 2));
    let to = px(app.x_at(first_cut / 2));
    app.handle(Event::Down(from, row));
    app.handle(Event::Move(to, row));
    app.handle(Event::Up(to, row));
    assert_eq!(app.timeline.clips()[0].start, first_cut);
    let anchor = app.frames[16] - first_cut;
    app.zoom_at(8., anchor);
    app.draw();
    assert!(app.pan > 0);
    let tr = app.track;
    let mid = app.x_at(anchor);
    let y = px(tr.y + 14);
    let expected = |a: &App, x: i32| {
        a.pan + ((x - tr.x) as f64 * a.visible() as f64 / (tr.w - 1) as f64).round() as i64
    };
    for row in [px(tr.y - 9), y] {
        app.handle(Event::Down(px(mid), row));
        for dx in [2, 5, 9, 7, 3] {
            let x = mid + dx;
            app.handle(Event::Move(px(x), row));
            assert_eq!(app.output_time(), expected(app, x));
            assert_eq!(app.x_at(app.output_time()), x);
        }
        let x = mid + 3;
        app.handle(Event::Up(px(x), row));
        let target = expected(app, x);
        let frame = nearest(&app.frames, target + first_cut);
        assert_ne!(target, frame - first_cut);
        until(app, "exact pointer preview", |a| a.preview_time == frame);
        assert_eq!(
            app.output_time(),
            target,
            "preview completion moved the playhead"
        );
    }
    let cut = nearest(&app.frames, expected(app, mid + 3) + first_cut);
    let split = app.hits.iter().find(|(_, a)| *a == Act::Split).unwrap().0;
    let (sx, sy) = (px(split.x + split.w / 2), px(split.y + split.h / 2));
    app.handle(Event::Down(sx, sy));
    app.handle(Event::Up(sx, sy));
    assert_eq!(
        app.timeline.clips()[0],
        Clip {
            start: first_cut,
            end: cut
        }
    );
    assert_eq!(app.timeline.clips()[1].start, cut);
    app.draw();
    let edge = app.x_at(cut - first_cut);
    let clips = app.timeline.clips().to_vec();
    for x in [edge - 2, edge + 2, edge] {
        app.handle(Event::Down(px(x), y));
        assert_eq!(app.x_at(app.output_time()), x);
        app.handle(Event::Up(px(x), y));
        assert_eq!(app.x_at(app.output_time()), x);
        assert_eq!(
            app.timeline.clips(),
            clips.as_slice(),
            "click triggered a trim"
        );
    }
    app.key(83, false, false);
    assert_eq!(
        app.timeline.clips(),
        clips.as_slice(),
        "split on an existing boundary"
    );
    // A deliberate trim still works after an ordinary click on its handle.
    let next = app.frames[17];
    let end_x = app.x_at(next - first_cut) - 2;
    app.handle(Event::Down(px(edge - 2), y));
    app.handle(Event::Move(px(end_x), y));
    app.handle(Event::Up(px(end_x), y));
    assert_eq!(app.timeline.clips()[0].end, next);
    app.action(Act::Fit);
    app.draw();
    let right = px(tr.x + tr.w - 1);
    app.handle(Event::Down(right, y));
    app.handle(Event::Up(right, y));
    assert_eq!(app.output_time(), app.timeline.total());
    assert!(!app.enabled(Act::Split));
    while app.timeline.can_undo() {
        app.action(Act::Undo);
    }
    app.draw();
}

fn check_cut_playback(app: &mut App, repo: &Path, tools: &Path) {
    let temp = tempfile::tempdir_in(repo.join("target")).unwrap();
    let fixture = temp.path().join("컷 재생.mp4");
    let mut filter = String::from(
        "testsrc2=s=192x108:r=25:d=6,drawbox=w=60:h=60:c=red:t=fill:enable='lt(t,2)',drawbox=w=60:h=60:c=lime:t=fill:enable='between(t,2,3.99)',drawbox=w=60:h=60:c=blue:t=fill:enable='gte(t,4)',drawbox=x=64:y=0:w=128:h=16:c=black:t=fill",
    );
    for bit in 0..8 {
        filter.push_str(&format!(
            ",drawbox=x={}:y=0:w=16:h=16:c=white:t=fill:enable='bitand(n,{})'",
            64 + bit * 16,
            1 << bit
        ));
    }
    let out = Command::new(tools.join("ffmpeg.exe"))
        .creation_flags(0x08000000)
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            &filter,
            "-c:v",
            "libx264",
            "-g",
            "100",
            "-sc_threshold",
            "0",
        ])
        .arg(&fixture)
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.stderr);
    app.open(fixture);
    until(app, "new media playing", |a| {
        a.engine
            .as_ref()
            .is_some_and(|e| e.time() > 100_000 && e.has_video())
    });
    app.key(69, true, false);
    until(app, "indexed", |a| a.ready() && a.preview.is_some());
    let frames = std::mem::take(&mut app.frames);
    app.seek(0, true);
    app.key(VK_SPACE as u32, false, false);
    until(app, "preview before indexing completes", |a| {
        a.playing && a.cursor > 250_000 && a.native_video
    });
    let mut previous = app.cursor;
    let mut small_steps = 0;
    until(app, "playhead moves between coarse decoder updates", |a| {
        let delta = a.cursor - previous;
        if delta != 0 {
            small_steps = if (1..100_000).contains(&delta) {
                small_steps + 1
            } else {
                0
            };
            previous = a.cursor;
        }
        a.playing && a.native_video && small_steps >= 4
    });
    app.tx
        .send(Msg::Frames(app.generation, Ok(frames)))
        .unwrap();
    app.receive();
    assert!(app.playing, "finishing indexing paused the video");
    app.key(VK_SPACE as u32, false, false);
    for t in [1_000_000, 2_000_000, 4_000_000] {
        app.seek(t, true);
        app.action(Act::Split);
    }
    // Blue tail, two adjacent red pieces, then a trimmed green section.
    app.timeline.reorder(0);
    app.timeline.select(3);
    app.timeline.trim(Clip {
        start: 2_480_000,
        end: 3_840_000,
    });
    app.timeline.select(0);
    let snapshot = |app: &App, tag: &str| {
        let path = temp.path().join(format!("{tag}.png"));
        app.engine.as_ref().unwrap().snapshot(&path).unwrap();
        let out = Command::new(tools.join("ffmpeg.exe"))
            .creation_flags(0x08000000)
            .args(["-v", "error", "-i"])
            .arg(path)
            .args([
                "-frames:v",
                "1",
                "-pix_fmt",
                "rgb24",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{:?}", out.stderr);
        assert_eq!(out.stdout.len(), 192 * 108 * 3);
        out.stdout
    };
    // The blue tail is first on the output timeline. At 0.257 s the
    // covering source frame is #106 (4.240 s), but audio starts at 4.257 s.
    let pointer = 257_000;
    app.rate = 5;
    app.apply_audio();
    app.output_seek(pointer, true);
    assert_eq!(app.cursor, 4_240_000);
    app.key(VK_SPACE as u32, false, false);
    assert_eq!(
        app.output_time(),
        pointer,
        "Space rewound the clicked playhead"
    );
    assert_eq!(
        app.cursor, 4_257_000,
        "start must use source time in the reordered clip"
    );
    until(app, "first native surface after pointer seek", |a| {
        a.playing && a.native_video
    });
    let pixels = snapshot(app, "pointer-start");
    let mut first_frame = 0;
    for bit in 0..8 {
        if pixels[3 * (8 * 192 + 72 + bit * 16)] > 128 {
            first_frame |= 1 << bit;
        }
    }
    assert!(
        (106..=111).contains(&first_frame),
        "first native snapshot showed frame {first_frame}"
    );
    until(app, "motion after pointer seek", |a| {
        a.playing && a.cursor > 4_320_000
    });
    let paused_at = app.output_time();
    app.key(VK_SPACE as u32, false, false);
    assert_eq!(app.output_time(), paused_at);
    until(app, "native pause", |a| {
        a.engine.as_ref().is_some_and(|e| e.state() == 4)
    });
    app.tick();
    assert_eq!(app.output_time(), paused_at);
    app.key(VK_SPACE as u32, false, false);
    assert_eq!(app.output_time(), paused_at);
    assert!(app.native_video, "Space reopened a paused decoder");
    app.key(VK_SPACE as u32, false, false);
    app.output_seek(279_000, true);
    assert!(
        app.edit_run.is_none(),
        "moving a paused playhead must discard the old run"
    );
    assert_eq!(app.cursor, 4_280_000);
    app.key(VK_SPACE as u32, false, false);
    assert_eq!(app.output_time(), 279_000);
    assert_eq!(app.cursor, 4_279_000);
    app.seek(4_200_000, true);
    app.rate = 10;
    app.apply_audio();
    app.key(VK_SPACE as u32, false, false);
    for (i, time, color) in [
        (0, 4_550_000, 2usize),
        (1, 350_000, 0),
        (2, 1_350_000, 0),
        (3, 2_850_000, 1),
    ] {
        until(app, "play through the interior of each cut", |a| {
            a.native_video && a.timeline.selected() == i && a.cursor >= time && a.playing
        });
        unsafe {
            use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsWindowVisible};
            let mut main = std::mem::zeroed();
            let mut surface = std::mem::zeroed();
            GetWindowRect(app.win.hwnd, &mut main);
            GetWindowRect(app.win.video, &mut surface);
            assert!(
                IsWindowVisible(app.win.video) != 0
                    && surface.top >= main.top
                    && surface.bottom <= main.bottom,
                "decoder is running outside the visible preview"
            );
        }
        let pixels = snapshot(app, &format!("cut-{i}"));
        let patch = &pixels[(192 * 20 + 20) * 3..][..3];
        assert!(
            patch[color] > 195 && patch[(color + 1) % 3] < 50 && patch[(color + 2) % 3] < 50,
            "clip {i} shows {patch:?}"
        );
        if i == 1 {
            let at = app.cursor;
            until(app, "motion inside the red clip", |a| {
                a.cursor > at + 200_000
            });
            assert!(
                pixels != snapshot(app, "moving"),
                "video froze within a clip"
            );
            app.key(VK_SPACE as u32, false, false);
            assert!(!app.playing);
            until(app, "exact pause picture", |a| {
                a.preview_time == a.cursor && a.preview.is_some()
            });
            app.key(VK_SPACE as u32, false, false);
        }
    }
    until(app, "last clip stops", |a| {
        !a.playing && a.preview_time == a.cursor
    });
    assert_eq!(app.cursor, 3_800_000);
    app.key(VK_SPACE as u32, false, false);
    until(app, "Space restarts the sequence after EOF", |a| {
        a.timeline.selected() == 0 && a.playing && a.cursor > 4_250_000
    });
    while app.timeline.clips().len() > 1 {
        app.action(Act::Del);
    }
    app.key(VK_SPACE as u32, false, false);
    app.action(Act::Del);
    assert!(!app.playing && app.edit_run.is_none());
    app.tick();
    // Restore the full source when going back to the player.
    app.action(Act::Edit);
    app.seek(310_000, true);
    app.key(VK_SPACE as u32, false, false);
    app.seek(710_000, true);
    until(app, "restore source", |a| {
        !a.bounded_input && a.restart.is_none()
    });
    assert!(app.playing);
    assert_eq!(app.cursor, 710_000);
}

#[test]
#[ignore = "uses the packaged FFmpeg binaries"]
fn exact_vfr_export_and_safe_cancel() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tools = repo.join("target/publish/HEVCPlayer/ffmpeg");
    let dir = tempfile::tempdir_in(repo.join("target")).unwrap();
    let input = dir.path().join("가변 프레임.mkv");
    let output = Command::new(tools.join("ffmpeg.exe"))
        .creation_flags(0x08000000)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=160x96:rate=60000/1001:duration=1",
            "-vf",
            "select='not(mod(n,3))+eq(mod(n,7),1)'",
            "-fps_mode",
            "vfr",
            "-c:v",
            "ffv1",
        ])
        .arg(&input)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    let job = Job::new().unwrap();
    for file in ["한글 영상 10bit.mov", "HEVC_4K.mkv"] {
        let src = Source::probe(&repo.join(".tools/samples").join(file), &tools, 0, &job).unwrap();
        assert_eq!(
            src.frames(&job).unwrap(),
            src.decoded_times(&job).unwrap(),
            "{file}"
        );
    }
    let source = Source::probe(&input, &tools, 0, &job).unwrap();
    let frames = source.frames(&job).unwrap();
    assert!(
        frames
            .windows(3)
            .any(|s| (s[2] - 2 * s[1] + s[0]).abs() > 2000)
    );
    let frame = |i: usize| Clip {
        start: frames[i],
        end: frames[i + 1],
    };
    let out = dir.path().join("편집.mp4");
    source
        .export(&[frame(9), frame(2), frame(5)], &out, &job, |_, _| {})
        .unwrap();
    let rendered = Source::probe(&out, &tools, 0, &job).unwrap();
    let times = rendered.frames(&job).unwrap();
    assert_eq!(times.len(), 3);
    for (&t, i) in times.iter().zip([9, 2, 5]) {
        let actual = rendered.picture(t, 160, 96, &job).unwrap();
        let expected = source.picture(frames[i], 160, 96, &job).unwrap();
        let delta = actual
            .bytes
            .iter()
            .zip(&expected.bytes)
            .map(|(a, b)| a.abs_diff(*b) as usize)
            .sum::<usize>() as f64
            / actual.bytes.len() as f64;
        assert!(delta < 4.0, "frame {i} mean delta {delta}");
    }
    let before = fs::read(&out).unwrap();
    let raw = Source::probe(
        &repo.join(".tools/samples/HEVC_Main8.hevc"),
        &tools,
        0,
        &job,
    )
    .unwrap();
    let raw_frames = raw.frames(&job).unwrap();
    for (src, slice) in [(&source, &frames[2..10]), (&raw, &raw_frames[2..10])] {
        let mut tiles = Vec::new();
        src.picture_span(slice, (144, 80), &job, |t, p| tiles.push((t, p)))
            .unwrap();
        assert_eq!(tiles.iter().map(|(t, _)| *t).collect::<Vec<_>>(), slice);
        for (t, image) in tiles {
            assert_eq!(
                image.bytes,
                src.picture(t, 144, 80, &job).unwrap().bytes,
                "thumbnail at {t}"
            );
        }
    }
    assert!(raw_frames.len() > 10 && raw_frames[9] > raw_frames[2]);
    let early = raw.picture(raw_frames[2], 160, 96, &job).unwrap();
    let late = raw.picture(raw_frames[9], 160, 96, &job).unwrap();
    assert_ne!(early.bytes, late.bytes);
    job.cancel();
    assert!(source.export(&[frame(0)], &out, &job, |_, _| {}).is_err());
    assert_eq!(fs::read(out).unwrap(), before);
}
