//! Child processes: no console window, and nothing outlives the app.
//!
//! yt-dlp starts FFmpeg and Deno itself, so stopping always means the whole tree;
//! `windows.rs` and `unix.rs` hold each system's way of doing that.
//! Nothing is ever looked up by name, so other programs are never touched.

use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

#[cfg(unix)]
#[path = "proc/unix.rs"]
mod os;
#[cfg(windows)]
#[path = "proc/windows.rs"]
mod os;

#[derive(Default)]
struct StopState {
    stopped: bool,
    running: Option<os::Tree>,
}

/// Stops one piece of work, including whatever process it has running.
#[derive(Clone, Default)]
pub struct Stop(Arc<Mutex<StopState>>);

impl Stop {
    pub fn stop(&self) {
        let mut s = self.0.lock().unwrap();
        s.stopped = true;
        if let Some(tree) = &s.running {
            tree.kill();
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.0.lock().unwrap().stopped
    }
}

pub struct Finished {
    pub ok: bool,
    pub stderr: String,
}

/// Runs a command to the end, passing each line it prints to `on_line`.
pub fn run(cmd: &mut Command, stop: &Stop, mut on_line: impl FnMut(&str)) -> std::io::Result<Finished> {
    run_with(cmd, stop, |out| {
        let mut line = Vec::new();
        while out.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            on_line(String::from_utf8_lossy(&line).trim_end());
            line.clear();
        }
    })
}

/// Runs a command to the end while `read` takes its output.
pub fn run_with(cmd: &mut Command, stop: &Stop, read: impl FnOnce(&mut dyn BufRead)) -> std::io::Result<Finished> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // At low priority: converting must not make rekordbox or playback stutter.
    os::prepare(cmd);

    let mut child = {
        // Held across the spawn, so a stop arriving now is seen before or after, never missed.
        let mut s = stop.0.lock().unwrap();
        if s.stopped {
            return Ok(Finished { ok: false, stderr: String::new() });
        }
        let mut child = cmd.spawn().map_err(|e| {
            std::io::Error::new(e.kind(), format!("could not start {}: {e}", cmd.get_program().to_string_lossy()))
        })?;
        match os::Tree::of(&child) {
            Ok(tree) => s.running = Some(tree),
            Err(e) => {
                let _ = child.kill();
                return Err(e);
            }
        }
        child
    };

    let mut stderr = child.stderr.take().unwrap();
    let errors = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });

    read(&mut BufReader::new(child.stdout.take().unwrap()));
    let status = child.wait()?;
    let stderr = errors.join().unwrap_or_default();
    stop.0.lock().unwrap().running = None;
    Ok(Finished { ok: status.success(), stderr })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn shell(windows: &str, unix: &str) -> Command {
        let (program, flag, line) = if cfg!(windows) { ("cmd", "/c", windows) } else { ("sh", "-c", unix) };
        let mut c = Command::new(program);
        c.args([flag, line]);
        c
    }

    #[test]
    fn collects_output_and_exit_code() {
        let mut lines = Vec::new();
        let r = run(
            &mut shell("echo one& echo two& echo bad 1>&2& exit 3", "echo one; echo two; echo bad >&2; exit 3"),
            &Stop::default(),
            |l| lines.push(l.trim().to_string()),
        )
        .unwrap();
        assert_eq!(lines, ["one", "two"]);
        assert!(!r.ok && r.stderr.contains("bad"));
    }

    #[test]
    fn stop_kills_grandchildren_too() {
        let stop = Stop::default();
        let s2 = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            s2.stop();
        });
        let start = Instant::now();
        // The shell starts a second program; if only the shell died, that one would hold the pipe open for 20 s.
        let r = run(&mut shell("ping -n 20 127.0.0.1", "sleep 20; true"), &stop, |_| {}).unwrap();
        assert!(!r.ok);
        assert!(start.elapsed() < Duration::from_secs(5), "took {:?}", start.elapsed());
        assert!(!run(&mut shell("echo no", "echo no"), &stop, |_| panic!("ran after stop")).unwrap().ok);
    }

    #[test]
    fn missing_program_is_named() {
        let e = run(&mut Command::new("no-such-tool.exe"), &Stop::default(), |_| {}).err().unwrap();
        assert!(e.to_string().contains("no-such-tool.exe"), "{e}");
    }
}
