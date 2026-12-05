//! Work that runs on a thread of its own, so the window keeps drawing.

use std::{
    any::Any,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{Receiver, TryRecvError, channel},
    },
};

/// How far a job is, counted in steps of its own choosing.
#[derive(Debug, Default)]
pub struct Progress {
    done: AtomicUsize,
    total: AtomicUsize,
    /// Highest share that was shown, the total grows as work is found.
    shown: AtomicUsize,
}

impl Progress {
    /// Share of the work that is done, it never goes back.
    pub fn fraction(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed).max(1);
        let done = self.done.load(Ordering::Relaxed).min(total);
        let now = done * 1000 / total;
        self.shown.fetch_max(now, Ordering::Relaxed).max(now) as f32 / 1000.0
    }

    /// Whether the job said how much work there is.
    pub fn known(&self) -> bool {
        self.total.load(Ordering::Relaxed) > 0
    }

    pub fn add(&self, steps: usize) {
        self.total.fetch_add(steps, Ordering::Relaxed);
    }

    pub fn step(&self) {
        self.done.fetch_add(1, Ordering::Relaxed);
    }

    /// Sets the share that is done, for work that does not count steps.
    pub fn set(&self, share: f32) {
        self.total.store(1000, Ordering::Relaxed);
        let done = (share.clamp(0.0, 1.0) * 1000.0) as usize;
        self.done.store(done, Ordering::Relaxed);
    }
}

/// What a job shares with the thread that started it.
#[derive(Debug)]
struct Shared {
    label: String,
    progress: Progress,
    cancel: AtomicBool,
    finished: AtomicBool,
}

/// Handed to the work of a job.
pub struct Context(Arc<Shared>);

impl Context {
    pub fn progress(&self) -> &Progress {
        &self.0.progress
    }

    /// The flag that asks the work to stop early.
    pub fn cancel(&self) -> &AtomicBool {
        &self.0.cancel
    }

    #[cfg(test)]
    pub fn cancelled(&self) -> bool {
        self.0.cancel.load(Ordering::Relaxed)
    }
}

/// Jobs that are listed in the status bar.
static RUNNING: Mutex<Vec<Weak<Shared>>> = Mutex::new(Vec::new());

/// Label and progress of every job that still works, `None` without a total.
pub fn running() -> Vec<(String, Option<f32>)> {
    let Ok(mut running) = RUNNING.lock() else {
        return Vec::new();
    };
    running.retain(|job| {
        job.upgrade()
            .is_some_and(|job| !job.finished.load(Ordering::Relaxed))
    });
    running
        .iter()
        .filter_map(Weak::upgrade)
        .map(|job| {
            let share = job.progress.known().then(|| job.progress.fraction());
            (job.label.clone(), share)
        })
        .collect()
}

/// A result a thread is working on.
pub struct Job<T> {
    shared: Arc<Shared>,
    result: Mutex<Receiver<Result<T, String>>>,
}

impl<T: Send + 'static> Job<T> {
    /// Starts `work` on a new thread, the label shows in the status bar.
    pub fn start(
        label: impl Into<String>,
        work: impl FnOnce(&Context) -> Result<T, String> + Send + 'static,
    ) -> Self {
        let job = Self::quiet(label, work);
        if let Ok(mut running) = RUNNING.lock() {
            running.push(Arc::downgrade(&job.shared));
        }
        job
    }

    /// Like `start`, without a line in the status bar.
    pub fn quiet(
        label: impl Into<String>,
        work: impl FnOnce(&Context) -> Result<T, String> + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            label: label.into(),
            progress: Progress::default(),
            cancel: AtomicBool::new(false),
            finished: AtomicBool::new(false),
        });
        let (sender, result) = channel();
        let context = Context(shared.clone());
        std::thread::spawn(move || {
            // a panic must end as an error, not as a job that never finishes
            let result = catch_unwind(AssertUnwindSafe(|| work(&context)))
                .unwrap_or_else(|panic| Err(panic_text(panic.as_ref())));
            context.0.finished.store(true, Ordering::Relaxed);
            let _ = sender.send(result);
        });
        Self {
            shared,
            result: Mutex::new(result),
        }
    }
}

impl<T> Job<T> {
    /// The result once the work is through. Drop the job after it returned one.
    pub fn poll(&self) -> Option<Result<T, String>> {
        let result = match self.result.lock() {
            Ok(result) => result.try_recv(),
            Err(_) => Err(TryRecvError::Disconnected),
        };
        match result {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("it stopped early".to_owned())),
        }
    }

    /// Blocks until the work is through.
    pub fn wait(self) -> Result<T, String> {
        let received = match self.result.into_inner() {
            Ok(result) => result.recv().ok(),
            Err(_) => None,
        };
        received.unwrap_or_else(|| Err("it stopped early".to_owned()))
    }

    /// Asks the work to stop, it still has to be polled.
    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }

    pub fn progress(&self) -> &Progress {
        &self.shared.progress
    }
}

fn panic_text(panic: &(dyn Any + Send)) -> String {
    let text = panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned());
    match text {
        Some(text) => format!("it crashed: {text}"),
        None => "it crashed".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_returns_its_result() {
        let job = Job::quiet("sum", |context| {
            context.progress().add(2);
            context.progress().step();
            context.progress().step();
            Ok(1 + 2)
        });
        assert_eq!(job.wait(), Ok(3));
    }

    #[test]
    fn a_panic_ends_as_an_error() {
        let job: Job<()> = Job::quiet("crash", |_| panic!("boom"));
        assert_eq!(job.wait(), Err("it crashed: boom".to_owned()));
    }

    #[test]
    fn a_job_sees_that_it_was_cancelled() {
        let job = Job::quiet("wait", |context| {
            while !context.cancelled() {
                std::thread::yield_now();
            }
            Ok(())
        });
        assert!(job.poll().is_none());
        job.cancel();
        assert_eq!(job.wait(), Ok(()));
    }

    #[test]
    fn progress_never_goes_back() {
        let progress = Progress::default();
        assert!(!progress.known());
        progress.add(2);
        progress.step();
        assert_eq!(progress.fraction(), 0.5);
        progress.add(6);
        assert_eq!(progress.fraction(), 0.5);
    }
}
