use libloading::os::windows::Library;
use std::{
    ffi::{CString, c_char, c_void},
    path::Path,
    ptr,
};

type Handle = *mut c_void;
type Result<T> = std::result::Result<T, String>;

// Resolve the bundled VLC C ABI once. The library outlives every function pointer.
macro_rules! api {
    ($($field:ident : $signature:ty),+ $(,)?) => {
        struct Api { $($field: $signature,)+ _library: Library }
        impl Api {
            unsafe fn load(path: &Path) -> Result<Self> {
                let library = unsafe { Library::load_with_flags(path, 0x00000008) }.map_err(|e| e.to_string())?;
                Ok(Self {
                    $($field: *unsafe { library.get(concat!("libvlc_", stringify!($field), "\0").as_bytes()) }.map_err(|e|e.to_string())?,)+
                    _library: library,
                })
            }
        }
    }
}
api! {
    new: unsafe extern "C" fn(i32,*const *const c_char)->Handle,
    release: unsafe extern "C" fn(Handle),
    media_player_new: unsafe extern "C" fn(Handle)->Handle,
    media_player_release: unsafe extern "C" fn(Handle),
    media_new_path: unsafe extern "C" fn(Handle,*const c_char)->Handle,
    media_release: unsafe extern "C" fn(Handle),
    media_add_option: unsafe extern "C" fn(Handle,*const c_char),
    media_player_set_media: unsafe extern "C" fn(Handle,Handle),
    media_player_set_hwnd: unsafe extern "C" fn(Handle,Handle),
    video_set_mouse_input: unsafe extern "C" fn(Handle,u32),
    video_set_key_input: unsafe extern "C" fn(Handle,u32),
    media_player_play: unsafe extern "C" fn(Handle)->i32,
    media_player_set_pause: unsafe extern "C" fn(Handle,i32),
    media_player_get_time: unsafe extern "C" fn(Handle)->i64,
    media_player_set_time: unsafe extern "C" fn(Handle,i64),
    media_player_get_length: unsafe extern "C" fn(Handle)->i64,
    media_player_get_state: unsafe extern "C" fn(Handle)->i32,
    media_player_set_rate: unsafe extern "C" fn(Handle,f32)->i32,
    audio_set_volume: unsafe extern "C" fn(Handle,i32)->i32,
    media_player_has_vout: unsafe extern "C" fn(Handle)->u32,
    video_get_size: unsafe extern "C" fn(Handle,u32,*mut u32,*mut u32)->i32,
    video_set_crop_geometry: unsafe extern "C" fn(Handle,*const c_char)
}

pub struct Engine {
    api: Api,
    instance: Handle,
    player: Handle,
}
// Ownership is transferred exactly once from the initialization thread to the UI thread.
unsafe impl Send for Engine {}
impl Engine {
    pub fn new(base: &Path) -> Result<Self> {
        let dir = base.join("libvlc/win-x64");
        let api = unsafe { Api::load(&dir.join("libvlc.dll"))? };
        let args = [
            c"--no-video-title-show",
            c"--no-osd",
            c"--no-spdif",
            c"--avcodec-hw=any",
            c"--stats",
            c"--no-plugins-scan",
        ];
        let args: Vec<_> = args.iter().map(|x| x.as_ptr()).collect();
        unsafe {
            let cached = dir.join("plugins/plugins.dat").is_file();
            let common = args.len() as i32 - 1;
            let mut instance = (api.new)(common + i32::from(cached), args.as_ptr());
            if instance.is_null() && cached {
                instance = (api.new)(common, args.as_ptr());
            }
            if instance.is_null() {
                return Err("재생 엔진을 시작할 수 없습니다.".into());
            }
            let player = (api.media_player_new)(instance);
            if player.is_null() {
                (api.release)(instance);
                return Err("재생기를 생성할 수 없습니다.".into());
            }
            (api.video_set_mouse_input)(player, 0);
            (api.video_set_key_input)(player, 0);
            Ok(Self {
                api,
                instance,
                player,
            })
        }
    }
    pub fn attach(&self, hwnd: Handle) {
        unsafe { (self.api.media_player_set_hwnd)(self.player, hwnd) }
    }
    pub fn open(&self, path: &Path, software: bool) -> Result<()> {
        self.open_range(path, software, None)
    }
    pub fn open_range(
        &self,
        path: &Path,
        software: bool,
        range: Option<crate::timeline::Clip>,
    ) -> Result<()> {
        let name = CString::new(path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        unsafe {
            let media = (self.api.media_new_path)(self.instance, name.as_ptr());
            if media == ptr::null_mut() {
                return Err("영상을 열 수 없습니다.".into());
            }
            if software {
                (self.api.media_add_option)(media, c":avcodec-hw=none".as_ptr());
            } else if range.is_none() && !path.to_string_lossy().starts_with(r"\\") {
                // Limit frames queued ahead for interactive local playback.
                // Preserve VLC's defaults for clip editing and fallback decoding.
                (self.api.media_add_option)(media, c":avcodec-threads=4".as_ptr());
                (self.api.media_add_option)(media, c":file-caching=500".as_ptr());
            }
            if let Some(clip) = range {
                (self.api.media_add_option)(media, c":no-input-fast-seek".as_ptr());
                for (key, time) in [("start-time", clip.start), ("stop-time", clip.end)] {
                    let option =
                        CString::new(format!(":{key}={}", crate::media::seconds(time))).unwrap();
                    (self.api.media_add_option)(media, option.as_ptr());
                }
            }
            (self.api.media_player_set_media)(self.player, media);
            (self.api.media_release)(media);
            if (self.api.media_player_play)(self.player) < 0 {
                return Err("재생을 시작할 수 없습니다.".into());
            }
        }
        Ok(())
    }

    pub fn pause(&self, value: bool) {
        unsafe { (self.api.media_player_set_pause)(self.player, value as i32) }
    }
    pub fn state(&self) -> i32 {
        unsafe { (self.api.media_player_get_state)(self.player) }
    }
    pub fn time(&self) -> i64 {
        unsafe { (self.api.media_player_get_time)(self.player).max(0) * 1000 }
    }
    pub fn length(&self) -> i64 {
        unsafe { (self.api.media_player_get_length)(self.player).max(0) * 1000 }
    }
    pub fn seek(&self, us: i64) {
        unsafe { (self.api.media_player_set_time)(self.player, (us.max(0) + 500) / 1000) }
    }
    pub fn volume(&self, n: i32) {
        unsafe {
            (self.api.audio_set_volume)(self.player, n);
        }
    }
    pub fn rate(&self, n: i32) {
        unsafe {
            (self.api.media_player_set_rate)(self.player, n as f32 / 10.0);
        }
    }
    pub fn has_video(&self) -> bool {
        unsafe { (self.api.media_player_has_vout)(self.player) > 0 }
    }
    pub fn video_size(&self) -> Option<(u32, u32)> {
        let (mut w, mut h) = (0u32, 0u32);
        unsafe {
            if (self.api.video_get_size)(self.player, 0, &mut w, &mut h) == 0 && w > 0 && h > 0 {
                Some((w, h))
            } else {
                None
            }
        }
    }
    pub fn set_crop(&self, geometry: Option<&str>) {
        unsafe {
            match geometry.and_then(|s| CString::new(s).ok()) {
                Some(c) => (self.api.video_set_crop_geometry)(self.player, c.as_ptr()),
                None => (self.api.video_set_crop_geometry)(self.player, ptr::null()),
            }
        }
    }
    #[cfg(test)]
    pub fn snapshot(&self, path: &Path) -> Result<()> {
        let name = CString::new(path.to_string_lossy().as_bytes()).unwrap();
        unsafe {
            let snapshot = self
                .api
                ._library
                .get::<unsafe extern "C" fn(Handle, u32, *const c_char, u32, u32) -> i32>(
                    b"libvlc_video_take_snapshot\0",
                )
                .map_err(|e| e.to_string())?;
            if snapshot(self.player, 0, name.as_ptr(), 192, 108) != 0 {
                return Err("No displayed VLC frame".into());
            }
        }
        Ok(())
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        unsafe {
            (self.api.media_player_release)(self.player);
            (self.api.release)(self.instance);
        }
    }
}
