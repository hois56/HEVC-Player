use crate::timeline::Clip;
use serde_json::Value;
use std::{
    ffi::OsStr,
    fs,
    io::{self, BufRead, BufReader, Read},
    mem::zeroed,
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::JobObjects::*,
};

pub type Result<T> = std::result::Result<T, String>;
pub struct Job {
    handle: HANDLE,
    cancelled: Mutex<bool>,
}
unsafe impl Send for Job {}
unsafe impl Sync for Job {}
impl Job {
    pub fn new() -> Result<Self> {
        unsafe {
            let h = CreateJobObjectW(ptr::null(), ptr::null());
            if h.is_null() {
                return Err(io::Error::last_os_error().to_string());
            }
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as _,
                size_of_val(&limits) as u32,
            ) == 0
            {
                let err = io::Error::last_os_error();
                CloseHandle(h);
                return Err(err.to_string());
            }
            Ok(Self {
                handle: h,
                cancelled: Mutex::new(false),
            })
        }
    }
    pub fn cancel(&self) {
        let mut flag = self.cancelled.lock().unwrap();
        *flag = true;
        unsafe {
            TerminateJobObject(self.handle, 1);
        }
    }
    fn start(&self, mut cmd: Command) -> Result<Child> {
        let guard = self.cancelled.lock().unwrap();
        if *guard {
            return Err("취소됨".into());
        }
        let mut child = cmd
            .creation_flags(0x08000000)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        if unsafe { AssignProcessToJobObject(self.handle, child.as_raw_handle()) } == 0 {
            let error = io::Error::last_os_error();
            let _ = child.kill();
            let _ = child.wait();
            return Err(error.to_string());
        }
        Ok(child)
    }
    fn run(&self, cmd: Command) -> Result<Vec<u8>> {
        let out = self
            .start(cmd)?
            .wait_with_output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(if *self.cancelled.lock().unwrap() {
                "취소됨".into()
            } else {
                String::from_utf8_lossy(&out.stderr)
                    .chars()
                    .take(500)
                    .collect()
            });
        }
        Ok(out.stdout)
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.handle);
        }
    }
}

pub fn seconds(us: i64) -> String {
    format!("{:.6}", us as f64 / 1_000_000.)
}
fn us(value: &str) -> Option<i64> {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|t| t.is_finite())
        .map(|t| (t * 1_000_000.).round() as i64)
}
#[derive(Clone)]
pub struct Source {
    pub path: PathBuf,
    pub tools: PathBuf,
    pub duration: i64,
    pub fps: f64,
    pub width: u32,
    pub height: u32,
    pub origin: i64,
    pub hdr: bool,
    elementary: bool,
    sample_count: Option<usize>,
    gpu_previews: Arc<AtomicBool>,
}
impl Source {
    fn command(&self, name: &str, args: &[&str]) -> Command {
        let mut c = Command::new(self.tools.join(name));
        c.args(args);
        c
    }
    pub fn probe(path: &Path, tools: &Path, fallback: i64, job: &Job) -> Result<Self> {
        let mut cmd = Command::new(tools.join("ffprobe.exe"));
        cmd.args([
            "-v",
            "error",
            "-select_streams",
            "V:0",
            "-show_streams",
            "-show_format",
            "-of",
            "json",
        ])
        .arg(path);
        let data: Value = serde_json::from_slice(&job.run(cmd)?).map_err(|e| e.to_string())?;
        let v = data["streams"].get(0).ok_or("영상 트랙이 없습니다.")?;
        let parse = |v: &Value| v.as_str().and_then(us);
        let origin = parse(&data["format"]["start_time"]).unwrap_or(0);
        let duration = parse(&v["duration"])
            .map(|d| d + parse(&v["start_time"]).unwrap_or(origin) - origin)
            .or_else(|| parse(&data["format"]["duration"]))
            .unwrap_or(fallback);
        let fps = ["avg_frame_rate", "r_frame_rate"]
            .iter()
            .filter_map(|key| {
                let (a, b) = v[*key].as_str()?.split_once('/')?;
                let ratio = a.parse::<f64>().ok()? / b.parse::<f64>().ok()?;
                (ratio > 0.0 && ratio.is_finite()).then_some(ratio)
            })
            .next()
            .unwrap_or(30.0);
        let format = data["format"]["format_name"].as_str().unwrap_or("");
        // These containers store AVC/HEVC access units in presentation-timed
        // samples. Accept the fast index only when every sample has a unique
        // display timestamp and the container's frame count agrees.
        let counted_samples = (format.starts_with("mov,") || format.starts_with("matroska,"))
            && matches!(v["codec_name"].as_str(), Some("h264" | "hevc"))
            && matches!(
                v["field_order"].as_str(),
                None | Some("unknown" | "progressive")
            );
        let sample_count = if counted_samples {
            v["nb_frames"]
                .as_str()
                .or(v["tags"]["NUMBER_OF_FRAMES"].as_str())
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|n| *n > 0)
        } else {
            None
        };
        Ok(Self {
            path: path.into(),
            gpu_previews: Arc::new(AtomicBool::new(
                v["width"]
                    .as_u64()
                    .unwrap_or(0)
                    .saturating_mul(v["height"].as_u64().unwrap_or(0))
                    >= 1920 * 1080
                    && matches!(
                        v["codec_name"].as_str(),
                        Some("hevc" | "h264" | "vp9" | "av1")
                    ),
            )),
            tools: tools.into(),
            duration,
            fps,
            sample_count,
            origin,
            elementary: matches!(
                data["format"]["format_name"].as_str(),
                Some("hevc" | "h264")
            ),
            width: v["width"].as_u64().unwrap_or(0) as _,
            height: v["height"].as_u64().unwrap_or(0) as _,
            hdr: matches!(
                v["color_transfer"].as_str(),
                Some("smpte2084" | "arib-std-b67")
            ),
        })
    }
    pub fn frames(&self, job: &Job) -> Result<Vec<i64>> {
        if let Some(count) = self.sample_count {
            let mut cmd = self.command(
                "ffprobe.exe",
                &[
                    "-v",
                    "error",
                    "-select_streams",
                    "V:0",
                    "-show_packets",
                    "-show_entries",
                    "packet=pts_time,flags",
                    "-of",
                    "csv=p=0",
                ],
            );
            cmd.arg(&self.path);
            if let Ok(bytes) = job.run(cmd) {
                let mut samples = Vec::new();
                for line in String::from_utf8_lossy(&bytes).lines() {
                    let mut fields = line.trim().split(',');
                    let Some(t) = fields.next().and_then(us) else {
                        samples.clear();
                        break;
                    };
                    let flags = fields.next().unwrap_or("");
                    if flags.is_empty() || flags.contains(['D', 'C']) || t < self.origin {
                        samples.clear();
                        break;
                    }
                    samples.push(t - self.origin);
                }
                samples.sort_unstable();
                samples.dedup();
                if samples.len() == count {
                    return Ok(samples);
                }
            }
        }
        self.decoded_times(job)
    }
    pub(super) fn decoded_times(&self, job: &Job) -> Result<Vec<i64>> {
        let mut c = self.command(
            "ffprobe.exe",
            &[
                "-v",
                "error",
                "-threads",
                "4",
                "-select_streams",
                "V:0",
                "-show_frames",
                "-show_entries",
                "frame=best_effort_timestamp_time,duration_time",
                "-of",
                "csv=p=0",
            ],
        );
        c.arg(&self.path);
        let out = job.run(c)?;
        let mut frames = Vec::new();
        let mut next = 0;
        for row in String::from_utf8_lossy(&out).lines() {
            let mut fields = row.trim().split(',');
            let timestamp = match fields.next() {
                Some("N/A") if self.elementary => next,
                Some(value) => match us(value) {
                    Some(t) => (t - self.origin).max(0),
                    None => continue,
                },
                None => continue,
            };
            let duration = fields
                .next()
                .and_then(us)
                .filter(|d| *d > 0)
                .unwrap_or_else(|| (1e6 / self.fps).round() as i64);
            next = timestamp + duration;
            frames.push(timestamp);
        }
        frames.sort_unstable();
        frames.dedup();
        if frames.is_empty() {
            return Err("프레임 타임스탬프를 읽을 수 없는 영상입니다.".into());
        }
        Ok(frames)
    }
    fn tone(&self) -> &str {
        if self.hdr {
            "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,"
        } else {
            ""
        }
    }
    fn decoder_at(&self, t: i64, gpu: bool) -> Command {
        let mut c = self.command("ffmpeg.exe", &["-nostdin", "-v", "error", "-threads", "4"]);
        if gpu {
            c.args(["-hwaccel", "d3d11va"]);
        }
        let time = seconds(t.max(0));
        // Elementary streams have no container seek index. Decode up to the
        // requested output timestamp to keep thumbnails and exports aligned.
        if self.elementary {
            c.arg("-i").arg(&self.path).args(["-ss", &time]);
        } else {
            c.args(["-ss", &time, "-i"]).arg(&self.path);
        }
        c
    }
    pub fn opening_picture(
        path: &Path,
        tools: &Path,
        w: i32,
        h: i32,
        job: &Job,
    ) -> Option<Picture> {
        let source = Self::probe(path, tools, 0, job).ok()?;
        // Avoid competing with the player for a second GPU session or
        // tone-mapping a UHD frame while native playback starts.
        if source.hdr || u64::from(source.width) * u64::from(source.height) > 1920 * 1080 {
            return None;
        }
        source.gpu_previews.store(false, Ordering::Relaxed);
        source.picture(0, w, h, job).ok()
    }
    pub fn picture(&self, t: i64, w: i32, h: i32, job: &Job) -> Result<Picture> {
        self.decode_preview(job, |gpu| {
            let mut c = self.decoder_at(t - 1, gpu);
            self.picture_output(&mut c, w, h, 1, "");
            let bytes = job.run(c)?;
            if bytes.len() != w as usize * h as usize * 4 {
                return Err("해당 프레임이 없습니다.".into());
            }
            Ok(Picture { w, h, bytes })
        })
    }
    fn decode_preview<T>(&self, job: &Job, mut decode: impl FnMut(bool) -> Result<T>) -> Result<T> {
        if self.gpu_previews.load(Ordering::Relaxed) {
            match decode(true) {
                Ok(value) => return Ok(value),
                Err(error) if *job.cancelled.lock().unwrap() => return Err(error),
                Err(_) => self.gpu_previews.store(false, Ordering::Relaxed),
            }
        }
        decode(false)
    }
    fn picture_output(&self, c: &mut Command, w: i32, h: i32, count: usize, prefix: &str) {
        // Preserve the input bit depth through the resize. Tone mapping the
        // smaller image keeps HDR previews responsive, particularly on UHD.
        let filter = format!(
            "{prefix}scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2:reset_sar=1,{}format=bgra,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1",
            self.tone()
        );
        c.args([
            "-map",
            "0:V:0",
            "-frames:v",
            &count.to_string(),
            "-an",
            "-sn",
            "-filter_threads",
            "1",
            "-vf",
            &filter,
            "-pix_fmt",
            "bgra",
            "-fps_mode",
            "passthrough",
            "-threads",
            "1",
            "-f",
            "rawvideo",
            "pipe:1",
        ]);
    }
    /// Decode adjacent indexed frames in one seek. Pair pixels with their
    /// actual PTS so a VFR gap or a seek past a keyframe cannot relabel tiles.
    pub fn picture_span(
        &self,
        times: &[i64],
        size: (i32, i32),
        job: &Job,
        mut publish: impl FnMut(i64, Picture),
    ) -> Result<()> {
        if times.is_empty() {
            return Ok(());
        }
        if let [t] = times {
            publish(*t, self.picture(*t, size.0, size.1, job)?);
            return Ok(());
        }
        self.decode_preview(job, |gpu| {
            self.stream_pictures(times, size, job, gpu, &mut publish)
        })
    }
    fn stream_pictures(
        &self,
        times: &[i64],
        (w, h): (i32, i32),
        job: &Job,
        gpu: bool,
        publish: &mut impl FnMut(i64, Picture),
    ) -> Result<()> {
        let mut c = self.command(
            "ffmpeg.exe",
            &[
                "-nostdin",
                "-hide_banner",
                "-nostats",
                "-v",
                "info",
                "-threads",
                "4",
                "-copyts",
            ],
        );
        let start = seconds((times[0] - 1).max(0));
        if gpu {
            c.args(["-hwaccel", "d3d11va"]);
        }
        let mut prefix = String::new();
        if self.elementary {
            prefix = format!("trim=start={start},");
        } else {
            c.args(["-ss", &start]);
        }
        c.arg("-i").arg(&self.path);
        prefix.push_str("settb=AVTB,showinfo=checksum=0,");
        self.picture_output(&mut c, w, h, times.len(), &prefix);
        let mut child = job.start(c)?;
        let mut pixels = child.stdout.take().unwrap();
        let log = child.stderr.take().unwrap();
        std::thread::scope(|scope| {
            let (tx, stamps) = std::sync::mpsc::channel();
            scope.spawn(move || {
                for bytes in BufReader::new(log)
                    .split(b'\n')
                    .map_while(std::result::Result::ok)
                {
                    let line = String::from_utf8_lossy(&bytes);
                    if line.contains("Parsed_showinfo") && line.contains(" n:") {
                        let pts = line
                            .split_once(" pts:")
                            .and_then(|(_, s)| s.split_whitespace().next()?.parse::<i64>().ok());
                        let _ = tx.send(pts);
                    }
                }
            });
            for _ in times {
                let mut bytes = vec![0; w as usize * h as usize * 4];
                if pixels.read_exact(&mut bytes).is_err() {
                    break;
                }
                // showinfo precedes the rawvideo output for this frame.
                let Ok(pts) = stamps.recv_timeout(std::time::Duration::from_secs(1)) else {
                    break;
                };
                if let Some(pts) = pts {
                    let t = pts - self.origin;
                    let i = times.partition_point(|&time| time < t - 1);
                    if let Some(&time) = times.get(i).filter(|&&v| v.abs_diff(t) <= 1) {
                        publish(time, Picture { w, h, bytes });
                    }
                }
            }
            // Closing the read end also releases a writer if its log format was unsupported.
            drop(pixels);
            let status = child.wait().map_err(|e| e.to_string())?;
            if status.success() {
                Ok(())
            } else {
                Err("타임라인 프레임을 읽을 수 없습니다.".into())
            }
        })
    }
    pub fn export(
        &self,
        clips: &[Clip],
        dest: &Path,
        job: &Job,
        progress: impl Fn(usize, usize),
    ) -> Result<()> {
        if clips.is_empty()
            || clips.len() > 100
            || clips
                .iter()
                .any(|c| c.start < 0 || c.end > self.duration || c.end <= c.start)
        {
            return Err("저장할 구간을 확인하세요.".into());
        }
        if !dest
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(OsStr::new("mp4")))
        {
            return Err("MP4 확장자를 사용하세요.".into());
        }
        if dest.exists() && fs::canonicalize(dest).ok() == fs::canonicalize(&self.path).ok() {
            return Err("원본과 다른 이름을 선택하세요.".into());
        }
        let stamp = || {
            fs::metadata(dest)
                .and_then(|m| Ok((m.len(), m.modified()?)))
                .ok()
        };
        let before = stamp();
        let work = tempfile::Builder::new()
            .prefix(".hevc-player-")
            .tempdir_in(dest.parent().ok_or("출력 폴더가 없습니다.")?)
            .map_err(|e| e.to_string())?;
        let mut manifest = String::from("ffconcat version 1.0\n");
        let multi = clips.len() > 1;
        let filter = format!(
            "{}scale=w='ceil(iw*sar/2)*2':h='ceil(ih/2)*2',setsar=1,format=yuv420p",
            self.tone()
        );
        for (i, clip) in clips.iter().enumerate() {
            let file = if multi {
                format!("clip{i:03}.mov")
            } else {
                "result.mp4".into()
            };
            let mut c = self.decoder_at(clip.start - 2, false);
            c.args([
                "-t",
                &seconds((clip.len() - 2).max(1)),
                "-map",
                "0:V:0",
                "-map",
                "0:a:0?",
                "-sn",
                "-dn",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-vf",
                &filter,
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "18",
                "-threads",
                "4",
                "-fps_mode",
                "vfr",
                "-enc_time_base:v",
                "1:1000000",
                "-video_track_timescale",
                "1000000",
            ]);
            if self.hdr {
                c.args([
                    "-color_primaries",
                    "bt709",
                    "-color_trc",
                    "bt709",
                    "-colorspace",
                    "bt709",
                ]);
            }
            if multi {
                c.args(["-c:a", "pcm_s16le"]);
            } else {
                c.args(["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"]);
            }
            c.current_dir(work.path()).arg(&file);
            job.run(c)?;
            progress(i + 1, clips.len());
            manifest += &format!("file {file}\nduration {}\n", seconds(clip.len()));
        }
        if multi {
            fs::write(work.path().join("list.ffconcat"), manifest).map_err(|e| e.to_string())?;
            let mut c = self.command(
                "ffmpeg.exe",
                &[
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "concat",
                    "-safe",
                    "1",
                    "-i",
                    "list.ffconcat",
                    "-map",
                    "0:v:0",
                    "-map",
                    "0:a:0?",
                    "-c:v",
                    "copy",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "192k",
                    "-movflags",
                    "+faststart",
                    "result.mp4",
                ],
            );
            c.current_dir(work.path());
            job.run(c)?;
        }
        let result = work.path().join("result.mp4");
        let mut probe = self.command(
            "ffprobe.exe",
            &[
                "-v",
                "error",
                "-select_streams",
                "V:0",
                "-show_entries",
                "stream=nb_frames",
                "-of",
                "csv=p=0",
            ],
        );
        probe.arg(&result);
        if String::from_utf8_lossy(&job.run(probe)?)
            .trim()
            .parse::<usize>()
            .unwrap_or(0)
            == 0
        {
            return Err("내보낸 파일에 프레임이 없습니다.".into());
        }
        let guard = job.cancelled.lock().unwrap();
        if *guard {
            return Err("취소됨".into());
        }
        if stamp() != before {
            return Err("저장 중 대상 파일이 변경되었습니다.".into());
        }
        let temp = tempfile::TempPath::try_from_path(result).map_err(|e| e.to_string())?;
        if before.is_some() {
            temp.persist(dest)
        } else {
            temp.persist_noclobber(dest)
        }
        .map_err(|e| e.to_string())?;
        Ok(())
    }
}
pub struct Picture {
    pub w: i32,
    pub h: i32,
    pub bytes: Vec<u8>,
}
