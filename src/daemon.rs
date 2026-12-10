//! Running in the background, and stopping a running wallpaper.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join(format!("lunascii-{}", unsafe { libc::getuid() })))
}

pub fn pid_path() -> PathBuf {
    runtime_dir().join("lunascii.pid")
}

pub fn log_path() -> PathBuf {
    runtime_dir().join("lunascii.log")
}

fn is_lunascii(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|c| c.trim() == "lunascii")
}

/// The pid of the running wallpaper, if any.
pub fn running() -> Option<i32> {
    let pid: i32 = std::fs::read_to_string(pid_path()).ok()?.trim().parse().ok()?;
    (pid > 0 && pid != std::process::id() as i32 && is_lunascii(pid)).then_some(pid)
}

/// Stops the running wallpaper. Returns whether one was running.
pub fn stop() -> bool {
    let Some(pid) = running() else {
        let _ = std::fs::remove_file(pid_path());
        return false;
    };
    unsafe { libc::kill(pid, libc::SIGTERM) };
    let until = Instant::now() + Duration::from_secs(2);
    while is_lunascii(pid) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    if is_lunascii(pid) {
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
    let _ = std::fs::remove_file(pid_path());
    true
}

/// Records this process as the running wallpaper.
pub fn write_pid() {
    let _ = std::fs::create_dir_all(runtime_dir());
    let _ = std::fs::write(pid_path(), std::process::id().to_string());
}

/// The `lunascii` player binary: this one, or one next to this program (the
/// settings app is installed beside it), or whatever `lunascii` is on PATH.
pub fn player_exe() -> std::path::PathBuf {
    let me = std::env::current_exe().ok();
    if let Some(me) = &me {
        if me.file_name().is_some_and(|n| n == "lunascii") {
            return me.clone();
        }
        if let Some(sib) = me.parent().map(|d| d.join("lunascii")) {
            if sib.is_file() {
                return sib;
            }
        }
    }
    "lunascii".into()
}

/// Replaces any running wallpaper with `lunascii run --foreground <what>`
/// detached in its own session, logging to the runtime dir.
pub fn spawn(what: &str) -> Result<i32, String> {
    stop();
    let exe = player_exe();
    let _ = std::fs::create_dir_all(runtime_dir());
    let log = std::fs::File::create(log_path()).map_err(|e| e.to_string())?;
    let mut cmd = Command::new(exe);
    cmd.args(["run", "--foreground", what]).stdin(Stdio::null()).stdout(log.try_clone().map_err(|e| e.to_string())?).stderr(log);
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let child = cmd.spawn().map_err(|e| e.to_string())?;
    Ok(child.id() as i32)
}
