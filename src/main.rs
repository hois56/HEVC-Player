#![windows_subsystem = "windows"]
mod app;
mod media;
mod timeline;
mod vlc;
mod window;

fn main() {
    let base = std::env::current_exe()
        .expect("executable path")
        .parent()
        .unwrap()
        .to_owned();
    let path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    match unsafe { window::Window::create() } {
        Ok(win) => app::App::new(win, base, path).run(),
        Err(e) => window::message(std::ptr::null_mut(), &e),
    }
}
