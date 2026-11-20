use std::{
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const CODEC_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

type CodecJob<Codec> = Box<dyn FnOnce(&mut IdleCodec<Codec>) + Send>;

pub(crate) struct IdleCodec<Codec> {
    entry: Option<(Codec, Instant)>,
    timeout: Duration,
}

impl<Codec> IdleCodec<Codec> {
    fn new(timeout: Duration) -> Self {
        Self {
            entry: None,
            timeout,
        }
    }

    pub(crate) fn take(&mut self) -> Option<Codec> {
        self.entry
            .take()
            .filter(|(_, expires)| Instant::now() < *expires)
            .map(|(codec, _)| codec)
    }

    pub(crate) fn store(&mut self, codec: Codec) {
        self.entry = Some((codec, Instant::now() + self.timeout));
    }

    pub(crate) fn clear(&mut self) {
        self.entry.take();
    }

    pub(crate) fn receive<Message>(
        &mut self,
        receiver: &mpsc::Receiver<Message>,
    ) -> Option<Message> {
        if let Some((_, expires)) = &self.entry
            && let Some(remaining) = expires.checked_duration_since(Instant::now())
        {
            match receiver.recv_timeout(remaining) {
                Ok(message) => return Some(message),
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        self.clear();
        receiver.recv().ok()
    }
}

struct CodecWorker<Codec> {
    jobs: Option<mpsc::Sender<CodecJob<Codec>>>,
    thread: Option<JoinHandle<()>>,
}

impl<Codec: 'static> CodecWorker<Codec> {
    fn spawn(timeout: Duration) -> Self {
        let (jobs, queue) = mpsc::channel::<CodecJob<Codec>>();
        let thread = thread::spawn(move || {
            let mut idle = IdleCodec::new(timeout);
            while let Some(job) = idle.receive(&queue) {
                job(&mut idle);
            }
        });
        Self {
            jobs: Some(jobs),
            thread: Some(thread),
        }
    }

    fn submit(&self, job: CodecJob<Codec>) {
        self.jobs
            .as_ref()
            .expect("Codec worker stopped")
            .send(job)
            .unwrap_or_else(|_| panic!("Codec worker exited while idle"));
    }
}

impl<Codec> Drop for CodecWorker<Codec> {
    fn drop(&mut self) {
        self.jobs.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(crate) struct CodecWorkers<Codec> {
    idle: Mutex<Option<CodecWorker<Codec>>>,
    timeout: Duration,
}

impl<Codec> Default for CodecWorkers<Codec> {
    fn default() -> Self {
        Self {
            idle: Mutex::new(None),
            timeout: CODEC_IDLE_TIMEOUT,
        }
    }
}

impl<Codec: 'static> CodecWorkers<Codec> {
    pub(crate) fn start(
        self: &Arc<Self>,
        job: impl FnOnce(&mut IdleCodec<Codec>) + Send + 'static,
    ) -> CodecTask<Codec> {
        let worker = self
            .idle
            .lock()
            .unwrap()
            .take()
            .unwrap_or_else(|| CodecWorker::spawn(self.timeout));
        let (completed, completion) = mpsc::sync_channel(1);
        worker.submit(Box::new(move |idle| {
            job(idle);
            let _ = completed.send(());
        }));
        CodecTask {
            worker: Some(worker),
            completion,
            pool: self.clone(),
        }
    }

    pub(crate) fn release_idle(&self) {
        let idle = self.idle.lock().unwrap().take();
        drop(idle);
    }
}

pub(crate) struct CodecTask<Codec> {
    worker: Option<CodecWorker<Codec>>,
    completion: mpsc::Receiver<()>,
    pool: Arc<CodecWorkers<Codec>>,
}

impl<Codec> Drop for CodecTask<Codec> {
    fn drop(&mut self) {
        let worker = self.worker.take().unwrap();
        if self.completion.recv().is_err() {
            return;
        }
        let mut idle = self.pool.idle.lock().unwrap();
        if idle.is_none() {
            *idle = Some(worker);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    struct ThreadBoundCodec {
        marker: Rc<()>,
        dropped: mpsc::Sender<thread::ThreadId>,
    }

    impl Drop for ThreadBoundCodec {
        fn drop(&mut self) {
            let _ = self.dropped.send(thread::current().id());
        }
    }

    #[test]
    fn reuses_one_idle_worker_and_drops_its_codec_on_the_same_thread() {
        let workers = Arc::new(CodecWorkers::default());
        let (dropped, discarded) = mpsc::channel();
        let (started, original_thread) = mpsc::channel();
        drop(workers.start(move |idle| {
            idle.store(ThreadBoundCodec {
                marker: Rc::new(()),
                dropped,
            });
            started.send(thread::current().id()).unwrap();
        }));
        let thread_id = original_thread.recv().unwrap();

        let (checked, verification) = mpsc::channel();
        drop(workers.start(move |idle| {
            assert_eq!(thread::current().id(), thread_id);
            let cached = idle.take().unwrap();
            assert_eq!(Rc::strong_count(&cached.marker), 1);
            idle.store(cached);
            checked.send(()).unwrap();
        }));
        verification.recv().unwrap();
        workers.release_idle();
        assert_eq!(discarded.try_recv().unwrap(), thread_id);
    }

    #[test]
    fn parked_codec_expires_even_while_the_next_view_waits_for_packets() {
        let workers = Arc::new(CodecWorkers {
            idle: Mutex::new(None),
            timeout: Duration::from_millis(40),
        });
        let (dropped, discarded) = mpsc::channel();
        let (started, original_thread) = mpsc::channel();
        drop(workers.start(move |idle| {
            idle.store(ThreadBoundCodec {
                marker: Rc::new(()),
                dropped,
            });
            started.send(thread::current().id()).unwrap();
        }));
        let (packets, queue) = mpsc::channel::<()>();
        let waiting = workers.start(move |idle| {
            assert!(idle.receive(&queue).is_none());
        });
        let dropped_on = discarded.recv_timeout(Duration::from_secs(2));
        drop(packets);
        drop(waiting);
        assert_eq!(dropped_on.unwrap(), original_thread.recv().unwrap());
    }
}
