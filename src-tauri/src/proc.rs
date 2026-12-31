//! Child processes: no console window, and nothing outlives the app.
//!
//! Every child goes into its own Windows job object. Killing the job ends the
//! whole tree (yt-dlp starts FFmpeg and Deno itself), and because the job is
//! marked kill-on-close, Windows does the same if the app exits or crashes.
//! Nothing is ever looked up by name, so other programs are never touched.

use std::io::{BufRead, BufReader, Read};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};

struct Job(HANDLE);
// A job handle is a process-wide kernel handle; Windows allows use from any thread.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    fn new() -> std::io::Result<Job> {
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let job = Job(handle);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of_val(&info) as u32,
            );
            if ok == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(job)
        }
    }

    fn kill(&self) {
        unsafe { TerminateJobObject(self.0, 1) };
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

#[derive(Default)]
struct StopState {
    stopped: bool,
    running: Option<Arc<Job>>,
}

/// Stops one piece of work, including whatever process it has running.
#[derive(Clone, Default)]
pub struct Stop(Arc<Mutex<StopState>>);

impl Stop {
    pub fn stop(&self) {
        let mut s = self.0.lock().unwrap();
        s.stopped = true;
        if let Some(job) = &s.running {
            job.kill();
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
        .stderr(Stdio::piped())
        // Below normal: converting must not make rekordbox or playback stutter.
        .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);

    let mut child = {
        // Held across the spawn, so a stop arriving now is seen before or after, never missed.
        let mut s = stop.0.lock().unwrap();
        if s.stopped {
            return Ok(Finished { ok: false, stderr: String::new() });
        }
        let job = Arc::new(Job::new()?);
        let mut child = cmd.spawn().map_err(|e| {
            std::io::Error::new(e.kind(), format!("could not start {}: {e}", cmd.get_program().to_string_lossy()))
        })?;
        if unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle() as HANDLE) } == 0 {
            let e = std::io::Error::last_os_error();
            let _ = child.kill();
            return Err(e);
        }
        s.running = Some(job);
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

    #[test]
    fn collects_output_and_exit_code() {
        let mut lines = Vec::new();
        let r = run(
            Command::new("cmd").args(["/c", "echo one& echo two& echo bad 1>&2& exit 3"]),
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
        // cmd starts ping; if only cmd died, ping would hold the pipe open for 20 s.
        let r = run(Command::new("cmd").args(["/c", "ping -n 20 127.0.0.1"]), &stop, |_| {}).unwrap();
        assert!(!r.ok);
        assert!(start.elapsed() < Duration::from_secs(5), "took {:?}", start.elapsed());
        assert!(!run(Command::new("cmd").args(["/c", "echo no"]), &stop, |_| panic!("ran after stop")).unwrap().ok);
    }

    #[test]
    fn missing_program_is_named() {
        let e = run(&mut Command::new("no-such-tool.exe"), &Stop::default(), |_| {}).err().unwrap();
        assert!(e.to_string().contains("no-such-tool.exe"), "{e}");
    }
}
