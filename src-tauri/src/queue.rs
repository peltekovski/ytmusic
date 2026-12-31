//! A list of jobs worked through by a fixed number of threads.

use crate::proc::Stop;
use crate::quality::Report;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Waiting,
    Downloading,
    Converting,
    Done,
    Skipped,
    Failed,
    Stopped,
}

impl State {
    fn active(self) -> bool {
        matches!(self, State::Waiting | State::Downloading | State::Converting)
    }
}

/// What the interface shows for one job.
#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub queue: &'static str,
    pub id: String,
    pub artist: String,
    pub title: String,
    pub seconds: Option<f64>,
    pub state: State,
    pub percent: u8,
    /// One plain sentence.
    pub error: String,
    /// The tool's own words, for looking a problem up.
    pub detail: String,
    pub path: Option<PathBuf>,
    /// The outcome of a quality check.
    pub report: Option<Report>,
}

impl View {
    pub fn new(queue: &'static str, id: String, artist: String, title: String, seconds: Option<f64>) -> View {
        View {
            queue, id, artist, title, seconds,
            state: State::Waiting,
            percent: 0,
            error: String::new(),
            detail: String::new(),
            path: None,
            report: None,
        }
    }
}

#[derive(Debug)]
pub struct Failure {
    pub message: String,
    pub detail: String,
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Failure { message, detail: String::new() }
    }
}

struct Job<S> {
    spec: Arc<S>,
    view: View,
    stop: Stop,
}

struct Inner<S> {
    waiting: VecDeque<String>,
    jobs: HashMap<String, Job<S>>,
}

type Emit = Arc<dyn Fn(View) + Send + Sync>;

pub struct Queue<S> {
    inner: Mutex<Inner<S>>,
    wake: Condvar,
    emit: Emit,
}

/// Lets a running job report on itself.
pub struct Reporter<'a, S> {
    queue: &'a Queue<S>,
    id: &'a str,
    pub stop: Stop,
}

impl<S> Reporter<'_, S> {
    /// Changes the view, and tells the interface only if something visible changed.
    pub fn update(&self, change: impl FnOnce(&mut View)) {
        let mut inner = self.queue.inner.lock().unwrap();
        let view = &mut inner.jobs.get_mut(self.id).unwrap().view;
        let before = (view.state, view.percent, view.title.clone(), view.artist.clone());
        change(view);
        if before != (view.state, view.percent, view.title.clone(), view.artist.clone()) {
            (self.queue.emit)(view.clone());
        }
    }

    pub fn progress(&self, state: State, percent: f64) {
        self.update(|v| {
            v.state = state;
            v.percent = percent.clamp(0.0, 100.0) as u8;
        });
    }
}

impl<S: Send + Sync + 'static> Queue<S> {
    /// `run` returns the saved file and whether the job was skipped.
    pub fn start(
        workers: usize,
        emit: Emit,
        run: impl Fn(&S, &Reporter<S>) -> Result<(State, PathBuf), Failure> + Send + Sync + 'static,
    ) -> Arc<Queue<S>> {
        let q = Arc::new(Queue {
            inner: Mutex::new(Inner { waiting: VecDeque::new(), jobs: HashMap::new() }),
            wake: Condvar::new(),
            emit,
        });
        let run = Arc::new(run);
        for _ in 0..workers {
            let (q, run) = (q.clone(), run.clone());
            std::thread::spawn(move || loop {
                q.work_one(&*run);
            });
        }
        q
    }

    fn work_one(&self, run: &dyn Fn(&S, &Reporter<S>) -> Result<(State, PathBuf), Failure>) {
        let (id, spec, stop) = {
            let mut inner = self.inner.lock().unwrap();
            loop {
                match inner.waiting.pop_front() {
                    Some(id) => {
                        let j = &inner.jobs[&id];
                        break (id.clone(), j.spec.clone(), j.stop.clone());
                    }
                    None => inner = self.wake.wait(inner).unwrap(),
                }
            }
        };
        let reporter = Reporter { queue: self, id: &id, stop: stop.clone() };
        // A bug in one job must not end the worker thread and stall the rest.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&spec, &reporter)))
            .unwrap_or_else(|_| Err("Something went wrong inside YTMusic with this file.".to_string().into()));
        reporter.update(|v| match result {
            Ok((state, path)) => {
                v.state = state;
                v.percent = 100;
                v.path = Some(path);
            }
            Err(_) if stop.is_stopped() => v.state = State::Stopped,
            Err(f) => {
                v.state = State::Failed;
                v.error = f.message;
                v.detail = f.detail;
            }
        });
    }

    /// Adds jobs. One that is already waiting or running is left alone.
    pub fn add(&self, jobs: Vec<(S, View)>) {
        let mut inner = self.inner.lock().unwrap();
        for (spec, view) in jobs {
            if inner.jobs.get(&view.id).is_some_and(|j| j.view.state.active()) {
                continue;
            }
            (self.emit)(view.clone());
            inner.waiting.push_back(view.id.clone());
            inner.jobs.insert(view.id.clone(), Job { spec: Arc::new(spec), view, stop: Stop::default() });
        }
        self.wake.notify_all();
    }

    /// Stops the given jobs, or all of them.
    pub fn stop(&self, ids: Option<&[String]>) {
        let mut inner = self.inner.lock().unwrap();
        let chosen = |id: &String| ids.is_none_or(|l| l.contains(id));
        let waiting: Vec<String> = inner.waiting.iter().filter(|i| chosen(i)).cloned().collect();
        inner.waiting.retain(|i| !chosen(i));
        for id in &waiting {
            let j = inner.jobs.get_mut(id).unwrap();
            j.view.state = State::Stopped;
            (self.emit)(j.view.clone());
        }
        for (_, j) in inner.jobs.iter().filter(|(id, j)| chosen(id) && j.view.state.active()) {
            j.stop.stop();
        }
    }

    /// Puts failed and stopped jobs back in line.
    pub fn retry(&self, ids: &[String]) {
        let mut inner = self.inner.lock().unwrap();
        let Inner { waiting, jobs } = &mut *inner;
        for id in ids {
            let Some(j) = jobs.get_mut(id).filter(|j| matches!(j.view.state, State::Failed | State::Stopped)) else { continue };
            j.stop = Stop::default();
            j.view.state = State::Waiting;
            j.view.percent = 0;
            j.view.error.clear();
            j.view.detail.clear();
            waiting.push_back(id.clone());
            (self.emit)(j.view.clone());
        }
        self.wake.notify_all();
    }

    pub fn busy(&self) -> bool {
        self.inner.lock().unwrap().jobs.values().any(|j| j.view.state.active())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::sync::mpsc::channel;
    use std::time::Duration;

    fn view(id: &str) -> View {
        View::new("t", id.into(), String::new(), id.into(), None)
    }

    #[test]
    fn two_at_a_time_then_stop_and_retry() {
        static NOW: AtomicUsize = AtomicUsize::new(0);
        static MAX: AtomicUsize = AtomicUsize::new(0);
        static FAIL: AtomicUsize = AtomicUsize::new(1);
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let q = Queue::start(2, Arc::new(move |v: View| { let _ = tx.lock().unwrap().send((v.id, v.state)); }), |s: &u32, r| {
            MAX.fetch_max(NOW.fetch_add(1, SeqCst) + 1, SeqCst);
            for _ in 0..*s {
                if r.stop.is_stopped() { break; }
                std::thread::sleep(Duration::from_millis(10));
            }
            NOW.fetch_sub(1, SeqCst);
            if r.stop.is_stopped() { return Err(String::new().into()); }
            match r.id {
                "bad" if FAIL.swap(0, SeqCst) == 1 => Err("no".to_string().into()),
                "panic" => panic!("expected in this test"),
                _ => Ok((State::Done, "x".into())),
            }
        });
        let wait = |id: &str, st: State| loop {
            let (i, s) = rx.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| panic!("{id} never became {st:?}"));
            if i == id && s == st { break; }
        };
        q.add(vec![(5, view("a")), (5, view("b")), (5, view("c")), (1, view("panic")), (1, view("bad"))]);
        wait("bad", State::Failed);
        assert_eq!(MAX.load(SeqCst), 2);
        q.retry(&["bad".into(), "a".into()]);
        wait("bad", State::Done);
        while q.busy() { std::thread::sleep(Duration::from_millis(5)); }

        q.add(vec![(500, view("x")), (500, view("y")), (500, view("z"))]);
        std::thread::sleep(Duration::from_millis(50));
        q.stop(Some(&["x".into()]));
        wait("x", State::Stopped);
        q.stop(None);
        while q.busy() { rx.recv_timeout(Duration::from_secs(5)).unwrap(); }
    }
}
