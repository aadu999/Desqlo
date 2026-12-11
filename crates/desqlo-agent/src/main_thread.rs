//! Main-thread executor.
//!
//! On macOS, `enigo` calls HIToolbox / Text Input Source APIs (keyboard layout lookups for
//! Unicode keys and text) that must run on the process main thread, or the process may
//! abort. `desqlo-agent run` therefore parks the main thread in [`run`], moves the async
//! runtime to a spawned thread, and input backends submit their work with [`run_on_main`].
//! Jobs run one at a time, in submission order.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;
use std::sync::mpsc;
use std::thread;

/// Work submitted to the main thread.
pub type Job = Box<dyn FnOnce() + Send + 'static>;

enum Msg {
    Job(Job),
    Exit,
}

static EXECUTOR: OnceLock<mpsc::Sender<Msg>> = OnceLock::new();

const BODY_STACK_SIZE: usize = 8 * 1024 * 1024;

/// Whether a main-thread executor is running in this process.
pub fn is_installed() -> bool {
    EXECUTOR.get().is_some()
}

/// Queues `job` on the main-thread executor. Returns `false` (dropping the job) when no
/// executor is installed or it has already exited.
pub fn run_on_main(job: Job) -> bool {
    EXECUTOR
        .get()
        .is_some_and(|tx| tx.send(Msg::Job(job)).is_ok())
}

/// Runs `body` on a new thread while the calling thread executes jobs submitted through
/// [`run_on_main`], returning `body`'s result once it finishes (panics are propagated).
///
/// Only the first call installs the executor; later calls just run `body` inline.
pub fn run<T, F>(body: F) -> T
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    if EXECUTOR.set(tx.clone()).is_err() {
        return body();
    }

    /// Stops the executor loop even if `body` panics.
    struct ExitOnDrop(mpsc::Sender<Msg>);
    impl Drop for ExitOnDrop {
        fn drop(&mut self) {
            let _ = self.0.send(Msg::Exit);
        }
    }

    let handle = thread::Builder::new()
        .name("desqlo-runtime".into())
        .stack_size(BODY_STACK_SIZE)
        .spawn(move || {
            let _exit = ExitOnDrop(tx);
            body()
        })
        .expect("spawning runtime thread");

    // Jobs queued before `body` returned are still drained: their sends happen-before `Exit`.
    while let Ok(msg) = rx.recv() {
        match msg {
            Msg::Job(job) => {
                if catch_unwind(AssertUnwindSafe(job)).is_err() {
                    tracing::error!("main-thread job panicked");
                }
            }
            Msg::Exit => break,
        }
    }

    match handle.join() {
        Ok(value) => value,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    // The executor is process-global, so everything is exercised in a single test.
    #[test]
    fn test_jobs_run_on_executor_thread_in_order() {
        let executor_thread = thread::current().id();
        assert!(!run_on_main(Box::new(|| {})), "no executor installed yet");

        let (seen, order) = run(move || {
            assert!(is_installed());
            let (tx, rx) = mpsc::channel();
            for i in 0..100 {
                let tx = tx.clone();
                assert!(run_on_main(Box::new(move || {
                    let _ = tx.send((i, thread::current().id()));
                })));
            }
            // A panicking job must not take the executor down.
            assert!(run_on_main(Box::new(|| panic!("boom"))));
            let tx2 = tx.clone();
            assert!(run_on_main(Box::new(move || {
                let _ = tx2.send((100, thread::current().id()));
            })));
            let mut seen = Vec::new();
            let mut order = Vec::new();
            for _ in 0..101 {
                let (i, id) = rx.recv_timeout(Duration::from_secs(5)).expect("job ran");
                order.push(i);
                seen.push(id);
            }
            assert_ne!(thread::current().id(), executor_thread);
            (seen, order)
        });

        assert!(seen.iter().all(|id| *id == executor_thread));
        assert_eq!(order, (0..=100).collect::<Vec<_>>());
        // A second `run` executes inline.
        assert_eq!(run(|| 7), 7);
    }
}
