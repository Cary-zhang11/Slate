//! Session-local, single-writer queue. Window callbacks never wait on socket I/O.
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{atomic::AtomicBool, mpsc, Arc};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn enqueues_without_waiting_for_io_and_preserves_motion_near_release() {
        let queue = Arc::new(ControlQueue::<Vec<u8>>::default());
        queue.open().unwrap();
        let (entered, started) = mpsc::channel();
        let (unblock, blocked) = mpsc::channel();
        queue
            .post(None, move |out| {
                out.push(0);
                entered.send(()).unwrap();
                blocked.recv_timeout(Duration::from_secs(2)).unwrap();
            })
            .unwrap();
        let writer = queue.clone();
        let worker = thread::spawn(move || {
            let mut out = Vec::new();
            writer
                .run(&mut out, &AtomicBool::new(false), |out| {
                    out.last() != Some(&9)
                })
                .unwrap_err();
            out
        });
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        for pos in 1..=5 {
            queue.post(Some(7), move |out| out.push(pos)).unwrap();
        }
        queue.post(None, |out| out.push(6)).unwrap(); // UP is an ordering barrier.
        queue.post(Some(7), |out| out.push(7)).unwrap();
        queue.post(Some(8), |out| out.push(8)).unwrap();
        queue.post(None, |out| out.push(9)).unwrap();
        unblock.send(()).unwrap();
        assert_eq!(worker.join().unwrap(), [0, 1, 4, 5, 6, 7, 8, 9]);
    }

    #[test]
    fn cancellation_discards_stale_jobs_before_writing() {
        let queue = ControlQueue::<Vec<u8>>::default();
        queue.open().unwrap();
        queue.post(None, |out| out.push(1)).unwrap();
        let mut out = Vec::new();
        queue
            .run(&mut out, &AtomicBool::new(true), |_| true)
            .unwrap();
        assert!(out.is_empty());
        assert!(!queue.is_open());
        assert!(queue.post(None, |_| {}).is_err());
    }

    #[test]
    fn overload_closes_explicitly_instead_of_silently_dropping_an_edge() {
        let queue = ControlQueue::<()>::default();
        queue.open().unwrap();
        for _ in 0..MAX_PENDING {
            queue.post(None, |_| {}).unwrap();
        }
        assert!(queue.post(None, |_| {}).unwrap_err().contains("overload"));
        assert!(!queue.is_open());
        assert!(queue
            .run(&mut (), &AtomicBool::new(false), |_| true)
            .unwrap_err()
            .contains("overload"));
    }

    #[test]
    fn request_observes_actual_write_result_not_queue_acceptance() {
        let queue = Arc::new(ControlQueue::<()>::default());
        queue.open().unwrap();
        let writer = queue.clone();
        let worker = thread::spawn(move || writer.run(&mut (), &AtomicBool::new(false), |_| true));
        let result: Result<(), String> = queue.request(|_| Err("write failed".into()));
        assert_eq!(result.unwrap_err(), "write failed");
        queue.close();
        worker.join().unwrap().unwrap();
    }

    #[test]
    fn closing_between_dequeue_and_dispatch_drops_the_old_job() {
        let queue = ControlQueue::<Vec<u8>>::default();
        queue.open().unwrap();
        queue.post(None, |out| out.push(1)).unwrap();
        let mut out = Vec::new();
        queue
            .run_with_dequeue_hook(&mut out, &AtomicBool::new(false), |_| true, || queue.close())
            .unwrap();
        assert!(out.is_empty());
    }
}
use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Condvar, Mutex,
};
use std::time::Instant;

const MAX_PENDING: usize = 128;
const MAX_TIMING_SAMPLES: usize = 256;
type Operation<S> = Box<dyn FnOnce(&mut S) + Send>;

struct Job<S> {
    move_pointer: Option<i64>,
    queued_at: Instant,
    run: Operation<S>,
}

#[derive(Default)]
enum Status {
    #[default]
    Waiting,
    Open,
    Closed(Option<&'static str>),
}

struct Pending<S> {
    status: Status,
    jobs: VecDeque<Job<S>>,
}

pub(crate) struct ControlQueue<S> {
    pending: Mutex<Pending<S>>,
    ready: Condvar,
    closed: AtomicBool,
    timings: Mutex<VecDeque<(f64, f64)>>,
}

impl<S> Default for ControlQueue<S> {
    fn default() -> Self {
        Self {
            pending: Mutex::new(Pending {
                status: Status::Waiting,
                jobs: VecDeque::new(),
            }),
            ready: Condvar::new(),
            closed: AtomicBool::new(false),
            timings: Mutex::default(),
        }
    }
}

impl<S> ControlQueue<S> {
    pub(crate) fn open(&self) -> Result<(), String> {
        let mut pending = self
            .pending
            .lock()
            .map_err(|_| "control queue lock failed")?;
        if !matches!(pending.status, Status::Waiting) {
            return Err("control queue has already been started or closed".into());
        }
        pending.status = Status::Open;
        Ok(())
    }

    pub(crate) fn is_open(&self) -> bool {
        self.pending
            .lock()
            .is_ok_and(|p| matches!(p.status, Status::Open))
    }

    pub(crate) fn close(&self) {
        if let Ok(mut pending) = self.pending.lock() {
            if !matches!(pending.status, Status::Closed(_)) {
                self.closed.store(true, Ordering::Release);
                pending.status = Status::Closed(None);
                pending.jobs.clear();
            }
            self.ready.notify_one();
        }
    }

    pub(crate) fn post(
        &self,
        move_pointer: Option<i64>,
        run: impl FnOnce(&mut S) + Send + 'static,
    ) -> Result<(), String> {
        let mut pending = self
            .pending
            .lock()
            .map_err(|_| "control queue lock failed")?;
        if !matches!(pending.status, Status::Open) {
            return Err("scrcpy control queue is not connected".into());
        }
        let n = pending.jobs.len();
        // Keep the first and latest two positions of a backed-up contiguous
        // run for one pointer. Never merge across another pointer or an edge.
        if move_pointer.is_some()
            && n >= 3
            && pending
                .jobs
                .iter()
                .rev()
                .take(3)
                .all(|job| job.move_pointer == move_pointer)
        {
            pending.jobs.remove(n - 2);
        } else if n == MAX_PENDING {
            // An overload cannot safely discard arbitrary DOWN/UP/key events.
            // Fail the session explicitly; the writer releases delivered inputs.
            let error = "scrcpy control queue overload";
            self.closed.store(true, Ordering::Release);
            pending.status = Status::Closed(Some(error));
            pending.jobs.clear();
            self.ready.notify_one();
            return Err(error.into());
        }
        pending.jobs.push_back(Job {
            move_pointer,
            queued_at: Instant::now(),
            run: Box::new(run),
        });
        self.ready.notify_one();
        Ok(())
    }

    pub(crate) fn request<T: Send + 'static>(
        &self,
        run: impl FnOnce(&mut S) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let (done, result) = mpsc::channel();
        self.post(None, move |state| {
            let _ = done.send(run(state));
        })?;
        result
            .recv()
            .map_err(|_| "scrcpy control queue closed before writing".to_string())?
    }

    pub(crate) fn take_timing(&self) -> (Vec<f64>, Vec<f64>) {
        // Move samples out before allocating the two percentile inputs.
        let samples = self.timings.lock().map(|mut s| std::mem::take(&mut *s));
        samples.map(|s| s.into_iter().unzip()).unwrap_or_default()
    }

    pub(crate) fn run(
        &self,
        state: &mut S,
        cancelled: &AtomicBool,
        connected: impl Fn(&S) -> bool,
    ) -> Result<(), String> {
        self.run_with_dequeue_hook(state, cancelled, connected, || {})
    }

    fn run_with_dequeue_hook(
        &self,
        state: &mut S,
        cancelled: &AtomicBool,
        connected: impl Fn(&S) -> bool,
        before_dispatch: impl Fn(),
    ) -> Result<(), String> {
        let result = (|| loop {
            let job = {
                let mut pending = self
                    .pending
                    .lock()
                    .map_err(|_| "control queue lock failed")?;
                loop {
                    if cancelled.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    match pending.status {
                        Status::Waiting => return Err("scrcpy control queue is not open".into()),
                        Status::Closed(reason) => return reason.map_or(Ok(()), |e| Err(e.into())),
                        Status::Open => {}
                    }
                    if let Some(job) = pending.jobs.pop_front() {
                        break job;
                    }
                    pending = self
                        .ready
                        .wait(pending)
                        .map_err(|_| "control queue lock failed")?;
                }
            };
            before_dispatch();
            if cancelled.load(Ordering::Acquire) {
                return Ok(());
            }
            let started = Instant::now();
            // Dequeue is not the write boundary. A replacement can close the
            // writer here; skip this job and retain the terminal queue result.
            if self.closed.load(Ordering::Acquire) {
                continue;
            }
            (job.run)(state);
            if let Ok(mut timings) = self.timings.try_lock() {
                if timings.len() == MAX_TIMING_SAMPLES {
                    timings.pop_front();
                }
                timings.push_back((
                    started.duration_since(job.queued_at).as_secs_f64() * 1000.0,
                    started.elapsed().as_secs_f64() * 1000.0,
                ));
            }
            if !connected(state) {
                return Err("scrcpy control socket write failed".into());
            }
        })();
        self.close();
        result
    }
}
