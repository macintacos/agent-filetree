//! The thread and job queue each single-thread background worker owns.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use crate::tree::CancelToken;

/// One background thread and its job queue. Dropping it cancels the token, closes the queue,
/// then joins the thread.
#[derive(Debug)]
pub(crate) struct Worker<J> {
    jobs: Option<Sender<J>>,
    shutdown: CancelToken,
    thread: Option<JoinHandle<()>>,
}

impl<J: Send + 'static> Worker<J> {
    /// Starts a thread on `run`, which must return once its queue closes. A `run` that ignores
    /// the token finishes every queued job before a drop returns.
    pub(crate) fn spawn(run: impl FnOnce(Receiver<J>, CancelToken) + Send + 'static) -> Self {
        let (jobs, queue) = mpsc::channel();
        let shutdown = CancelToken::new();

        let thread = {
            let shutdown = shutdown.clone();
            thread::spawn(move || run(queue, shutdown))
        };

        Self {
            jobs: Some(jobs),
            shutdown,
            thread: Some(thread),
        }
    }

    /// Queues `job` behind the ones already sent.
    pub(crate) fn submit(&self, job: J) {
        if let Some(jobs) = &self.jobs {
            // Fails only once the thread has ended, when nothing would run it.
            let _ = jobs.send(job);
        }
    }
}

impl<J> Drop for Worker<J> {
    fn drop(&mut self) {
        // Cancelled before the queue closes, so a run that checks the token skips the jobs still
        // queued.
        self.shutdown.cancel();
        self.jobs.take();
        if let Some(thread) = self.thread.take() {
            // A panic on the thread was already reported by the panic hook.
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropping_it_cancels_a_running_job_and_waits_for_it() {
        let (started, running) = mpsc::channel();
        let (stopped, outcome) = mpsc::channel();
        let worker = Worker::spawn(move |queue: Receiver<()>, shutdown| {
            queue.recv().unwrap();
            started.send(()).unwrap();
            // Blocks mid-job until the drop closes the queue, by when the token must be set.
            let closed = queue.recv().is_err();
            stopped.send((closed, shutdown.is_cancelled())).unwrap();
        });
        worker.submit(());
        running.recv().unwrap();

        drop(worker);

        assert_eq!(outcome.try_recv(), Ok((true, true)));
    }
}
