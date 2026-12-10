//! Work that runs on a thread of its own, so the window keeps drawing.

use std::{
    any::Any,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Condvar, LazyLock, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{Receiver, TryRecvError, channel},
    },
};

/// What a job that was stopped before it began ends with.
pub const STOPPED: &str = "stopped";

/// How soon a job that waits for a worker gets one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    /// Bakes and exports, nobody waits in front of them.
    Background,
    /// What the user asked for and looks at.
    Soon,
}

type Task = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Queue {
    waiting: Vec<(Priority, u64, Task)>,
    next: u64,
    workers: usize,
    idle: usize,
}

impl Queue {
    /// The most urgent task, the oldest among equals.
    fn take(&mut self) -> Option<Task> {
        let best = (self.waiting.iter().enumerate())
            .max_by_key(|(_, (priority, order, _))| (*priority, std::cmp::Reverse(*order)))
            .map(|(index, _)| index)?;
        Some(self.waiting.swap_remove(best).2)
    }
}

/// Threads that share the heavy work, so many jobs at once do not choke the window.
struct Pool {
    queue: Mutex<Queue>,
    wake: Condvar,
    limit: usize,
}

impl Pool {
    fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            queue: Mutex::default(),
            wake: Condvar::new(),
            limit: limit.max(1),
        })
    }

    fn push(self: &Arc<Self>, priority: Priority, task: Task) {
        let Ok(mut queue) = self.queue.lock() else {
            return;
        };
        let order = queue.next;
        queue.next += 1;
        queue.waiting.push((priority, order, task));
        if queue.idle == 0 && queue.workers < self.limit {
            queue.workers += 1;
            let pool = self.clone();
            std::thread::spawn(move || pool.work());
        }
        drop(queue);
        self.wake.notify_one();
    }

    fn work(&self) {
        let Ok(mut queue) = self.queue.lock() else {
            return;
        };
        loop {
            if let Some(task) = queue.take() {
                drop(queue);
                task();
                match self.queue.lock() {
                    Ok(next) => queue = next,
                    Err(_) => return,
                }
                continue;
            }
            queue.idle += 1;
            match self.wake.wait(queue) {
                Ok(next) => queue = next,
                Err(_) => return,
            }
            queue.idle -= 1;
        }
    }
}

/// Threads the heavy jobs may use, two cores stay free for the window.
pub fn threads() -> usize {
    let cores = std::thread::available_parallelism().map_or(4, usize::from);
    cores.saturating_sub(2).max(1)
}

static POOL: LazyLock<Arc<Pool>> = LazyLock::new(|| Pool::new(threads()));
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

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
    id: u64,
    label: String,
    progress: Progress,
    cancel: AtomicBool,
    finished: AtomicBool,
    /// Still waits for a worker.
    queued: AtomicBool,
    /// Whether the work looks at `cancel`, so the status bar may offer to stop it.
    stoppable: AtomicBool,
    /// Stopped from the status bar.
    stopped: AtomicBool,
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

/// Jobs of any kind whose thread still works.
static WORKING: AtomicUsize = AtomicUsize::new(0);

/// Whether a job still works, listed in the status bar or not.
pub fn working() -> bool {
    WORKING.load(Ordering::Relaxed) > 0
}

/// Counts as a working job while it lives, for work that has a thread of its own.
pub struct Busy(());

impl Busy {
    pub fn new() -> Self {
        WORKING.fetch_add(1, Ordering::Relaxed);
        Self(())
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        WORKING.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Takes the job of this thread out of the working ones while it lives, for a
/// job that only waits, like for a game that runs next to the editor.
pub struct Waiting(());

impl Waiting {
    pub fn new() -> Self {
        WORKING.fetch_sub(1, Ordering::Relaxed);
        Self(())
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        WORKING.fetch_add(1, Ordering::Relaxed);
    }
}

/// Jobs that are listed in the status bar.
static RUNNING: Mutex<Vec<Weak<Shared>>> = Mutex::new(Vec::new());

/// A line of the status bar.
pub struct Listed {
    pub id: u64,
    pub label: String,
    /// `None` without a total.
    pub share: Option<f32>,
    /// Waits for a free worker.
    pub queued: bool,
    pub stoppable: bool,
}

/// Asks a listed job to stop.
pub fn stop(id: u64) {
    let Ok(running) = RUNNING.lock() else {
        return;
    };
    for job in running.iter().filter_map(Weak::upgrade) {
        if job.id == id {
            job.stopped.store(true, Ordering::Relaxed);
            job.cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// Every listed job that waits or still works.
pub fn running() -> Vec<Listed> {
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
            let queued = job.queued.load(Ordering::Relaxed);
            Listed {
                id: job.id,
                label: job.label.clone(),
                share: job.progress.known().then(|| job.progress.fraction()),
                queued,
                // one that did not begin yet can always be left out
                stoppable: (queued || job.stoppable.load(Ordering::Relaxed))
                    && !job.cancel.load(Ordering::Relaxed),
            }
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
        Self::launch(label.into(), true, None, &POOL, work)
    }

    /// Like `start`, without a line in the status bar.
    pub fn quiet(
        label: impl Into<String>,
        work: impl FnOnce(&Context) -> Result<T, String> + Send + 'static,
    ) -> Self {
        Self::launch(label.into(), false, None, &POOL, work)
    }

    /// Heavy work that waits for a free worker, the most urgent first.
    pub fn pooled(
        label: impl Into<String>,
        priority: Priority,
        work: impl FnOnce(&Context) -> Result<T, String> + Send + 'static,
    ) -> Self {
        Self::launch(label.into(), true, Some(priority), &POOL, work)
    }

    fn launch(
        label: String,
        listed: bool,
        priority: Option<Priority>,
        pool: &Arc<Pool>,
        work: impl FnOnce(&Context) -> Result<T, String> + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            label,
            progress: Progress::default(),
            cancel: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            queued: AtomicBool::new(priority.is_some()),
            stoppable: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
        });
        let (sender, result) = channel();
        let context = Context(shared.clone());
        WORKING.fetch_add(1, Ordering::Relaxed);
        let task = move || {
            let waited = context.0.queued.swap(false, Ordering::Relaxed);
            let result = if waited && context.0.cancel.load(Ordering::Relaxed) {
                Err(STOPPED.to_owned())
            } else {
                // a panic must end as an error, not as a job that never finishes
                catch_unwind(AssertUnwindSafe(|| work(&context)))
                    .unwrap_or_else(|panic| Err(panic_text(panic.as_ref())))
            };
            context.0.finished.store(true, Ordering::Relaxed);
            WORKING.fetch_sub(1, Ordering::Relaxed);
            let _ = sender.send(result);
        };
        if listed && let Ok(mut running) = RUNNING.lock() {
            running.push(Arc::downgrade(&shared));
        }
        match priority {
            Some(priority) => pool.push(priority, Box::new(task)),
            None => drop(std::thread::spawn(task)),
        }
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

    /// Says that the work looks at the cancel flag, the status bar offers to stop it.
    pub fn stoppable(self) -> Self {
        self.shared.stoppable.store(true, Ordering::Relaxed);
        self
    }

    /// Whether it was stopped from the status bar.
    pub fn stopped(&self) -> bool {
        self.shared.stopped.load(Ordering::Relaxed)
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
    fn the_pool_runs_the_most_urgent_job_first() {
        let pool = Pool::new(1);
        let (hold, held) = channel::<()>();
        let order = Arc::new(Mutex::new(Vec::new()));
        let job = |name: &'static str, priority| {
            let order = order.clone();
            Job::launch(name.to_owned(), false, Some(priority), &pool, move |_| {
                order.lock().unwrap().push(name);
                Ok(())
            })
        };
        let first = Job::launch(
            "first".to_owned(),
            false,
            Some(Priority::Background),
            &pool,
            move |_| held.recv().map_err(|error| error.to_string()),
        );
        // the only worker is taken before the others are queued
        while first.shared.queued.load(Ordering::Relaxed) {
            std::thread::yield_now();
        }
        let jobs = [
            job("bake", Priority::Background),
            job("export", Priority::Background),
            job("fit", Priority::Soon),
        ];
        hold.send(()).unwrap();
        assert_eq!(first.wait(), Ok(()));
        for job in jobs {
            assert_eq!(job.wait(), Ok(()));
        }
        assert_eq!(*order.lock().unwrap(), ["fit", "bake", "export"]);
    }

    #[test]
    fn a_job_stopped_while_it_waits_never_runs() {
        let pool = Pool::new(1);
        let (hold, held) = channel::<()>();
        let first = Job::launch("first".to_owned(), true, Some(Priority::Soon), &pool, {
            move |_| held.recv().map_err(|error| error.to_string())
        });
        let waiting: Job<()> = Job::launch(
            "second".to_owned(),
            true,
            Some(Priority::Soon),
            &pool,
            |_| panic!("it ran"),
        );
        let listed = running();
        let line = listed.iter().find(|line| line.id == waiting.shared.id);
        assert!(line.is_some_and(|line| line.queued && line.stoppable));
        stop(waiting.shared.id);
        assert!(waiting.stopped());
        hold.send(()).unwrap();
        assert_eq!(first.wait(), Ok(()));
        assert_eq!(waiting.wait(), Err(STOPPED.to_owned()));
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
