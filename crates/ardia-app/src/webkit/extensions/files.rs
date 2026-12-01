use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};

use futures::channel::oneshot;

type Job = Box<dyn FnOnce() + Send>;

fn queue() -> &'static Sender<Job> {
    static QUEUE: OnceLock<Sender<Job>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let (jobs, waiting) = channel::<Job>();
        let started = std::thread::Builder::new()
            .name("ardia-extension-files".into())
            .spawn(move || waiting.into_iter().for_each(|job| job()));
        if let Err(problem) = started {
            log::error!("extension files can't be worked on: {problem}");
        }
        jobs
    })
}

pub async fn run<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (answer, reply) = oneshot::channel();
    let _ = queue().send(Box::new(move || {
        let _ = answer.send(work());
    }));
    reply
        .await
        .unwrap_or_else(|_| Err("The extension files couldn't be read.".to_owned()))
}

pub struct Discard(pub PathBuf);

impl Drop for Discard {
    fn drop(&mut self) {
        let folder = std::mem::take(&mut self.0);
        let _ = queue().send(Box::new(move || match std::fs::remove_dir_all(&folder) {
            Err(problem) if problem.kind() != std::io::ErrorKind::NotFound => {
                log::warn!("a temporary extension copy stayed on disk: {problem}");
            }
            _ => {}
        }));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[test]
    fn file_work_runs_in_the_order_it_was_asked_for() {
        let root = tempfile::tempdir().expect("scratch");
        let copy = root.path().join("copy");
        std::fs::create_dir(&copy).expect("copy");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let noting = |label: &'static str| {
            let seen = seen.clone();
            let copy = copy.clone();
            run(move || {
                seen.lock().expect("lock").push((label, copy.exists()));
                Ok(())
            })
        };
        let before = noting("before");
        let discard = Discard(copy.clone());
        let first = futures::executor::block_on(before);
        drop(discard);
        let after = futures::executor::block_on(noting("after"));
        assert_eq!((first, after), (Ok(()), Ok(())));
        assert_eq!(
            *seen.lock().expect("lock"),
            [("before", true), ("after", false)]
        );
    }
}
