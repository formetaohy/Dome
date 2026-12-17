use dome_scene::{Cancel, Scene, SceneCache, Schema};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

struct Job {
    generation: u64,
    path: PathBuf,
    root: PathBuf,
    schema: Arc<dyn Schema>,
    cancel: Cancel,
    changes: Vec<PathBuf>,
}

pub struct SceneLoader {
    jobs: Option<Sender<Job>>,
    results: mpsc::Receiver<(u64, Result<Scene, String>)>,
    latest: Arc<AtomicU64>,
    cancel: Option<Cancel>,
    generation: u64,
    worker: Option<JoinHandle<()>>,
}

impl SceneLoader {
    pub fn new() -> Self {
        let (jobs, requests) = mpsc::channel::<Job>();
        let (responses, results) = mpsc::channel::<(u64, Result<Scene, String>)>();
        let latest = Arc::new(AtomicU64::new(0));
        let worker_latest = Arc::clone(&latest);
        let worker = thread::Builder::new()
            .name(String::from("dome scene"))
            .spawn(move || {
                let mut cache = SceneCache::new();
                while let Ok(job) = requests.recv() {
                    if job.generation != worker_latest.load(Ordering::SeqCst)
                        || job.cancel.is_cancelled()
                    {
                        continue;
                    }
                    let result =
                        cache.load(&job.path, job.root, job.schema, &job.cancel, &job.changes);
                    if job.generation != worker_latest.load(Ordering::SeqCst)
                        || job.cancel.is_cancelled()
                    {
                        continue;
                    }
                    if responses.send((job.generation, result)).is_err() {
                        return;
                    }
                }
            })
            .expect("the scene loader starts");
        Self {
            jobs: Some(jobs),
            results,
            latest,
            cancel: None,
            generation: 0,
            worker: Some(worker),
        }
    }

    pub fn request_with_changes(
        &mut self,
        path: impl AsRef<Path>,
        root: impl Into<PathBuf>,
        schema: Arc<dyn Schema>,
        changes: &[PathBuf],
    ) -> u64 {
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let cancel = Cancel::new();
        self.cancel = Some(cancel.clone());
        self.latest.store(generation, Ordering::SeqCst);
        self.jobs
            .as_ref()
            .expect("a live loader holds its worker channel")
            .send(Job {
                generation,
                path: path.as_ref().to_path_buf(),
                root: root.into(),
                schema,
                cancel,
                changes: changes.to_vec(),
            })
            .expect("the scene loader accepts one request");
        generation
    }

    pub fn cancel(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
        self.generation = self.generation.wrapping_add(1);
        self.latest.store(self.generation, Ordering::SeqCst);
    }

    pub fn poll(&mut self) -> Option<Result<Scene, String>> {
        loop {
            match self.results.try_recv() {
                Ok((generation, result)) => {
                    if generation == self.generation {
                        return Some(result);
                    }
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    panic!("the scene loader stops before its worker reports")
                }
            }
        }
    }

    pub fn wait(&mut self, timeout: Duration) -> Option<Result<Scene, String>> {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            match self.results.recv_timeout(remaining) {
                Ok((generation, result)) => {
                    if generation == self.generation {
                        return Some(result);
                    }
                }
                Err(RecvTimeoutError::Timeout) => return None,
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("the scene loader stops before its worker reports")
                }
            }
        }
    }
}

impl Default for SceneLoader {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SceneLoader {
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
        self.latest.store(u64::MAX, Ordering::SeqCst);
        self.jobs.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_schema::Registry;
    use std::fs;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("dome-scene-loader-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_scene(dir: &Path, name: &str, node: &str) -> PathBuf {
        let path = dir.join(name);
        let text = format!(
            "format = \"dome_scene\"\nmodels = []\nimages = []\nmeshes = []\nmaterials = []\nsounds = []\nenvironments = []\nanimations = []\ngraphs = []\n[[nodes]]\nid = \"camera\"\ncamera = {{ vertical_fov = 60.0, near = 0.1, far = 1000.0 }}\n[[nodes]]\nid = \"{node}\"\n",
        );
        fs::write(&path, text).unwrap();
        path
    }

    fn schema() -> Arc<dyn Schema> {
        Arc::new(Registry::default())
    }

    fn node_id(scene: &Scene) -> &str {
        scene
            .nodes()
            .iter()
            .find(|node| node.id != "camera")
            .map(|node| node.id.as_str())
            .expect("the scene holds its subject node")
    }

    #[test]
    fn latest_request_wins_and_stale_results_are_dropped() {
        let dir = temp_dir("latest");
        let first = write_scene(&dir, "first.toml", "old");
        let second = write_scene(&dir, "second.toml", "new");
        let mut loader = SceneLoader::new();
        loader.request_with_changes(&first, &dir, schema(), &[]);
        loader.request_with_changes(&second, &dir, schema(), &[]);
        let result = loader
            .wait(Duration::from_secs(5))
            .expect("the second scene parses in time")
            .expect("the second scene parses");
        assert_eq!(node_id(&result), "new");
        assert!(loader.poll().is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancel_discards_a_finished_result() {
        let dir = temp_dir("cancel");
        let path = write_scene(&dir, "scene.toml", "old");
        let mut loader = SceneLoader::new();
        loader.request_with_changes(&path, &dir, schema(), &[]);
        loader.cancel();
        thread::sleep(Duration::from_millis(50));
        assert!(loader.poll().is_none());
        let fresh = write_scene(&dir, "fresh.toml", "fresh");
        loader.request_with_changes(&fresh, &dir, schema(), &[]);
        let result = loader
            .wait(Duration::from_secs(5))
            .expect("the fresh scene parses in time")
            .expect("the fresh scene parses");
        assert_eq!(node_id(&result), "fresh");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn requested_generation_cancels_its_predecessor() {
        let dir = temp_dir("predecessor");
        let path = write_scene(&dir, "scene.toml", "old");
        let mut loader = SceneLoader::new();
        loader.request_with_changes(&path, &dir, schema(), &[]);
        let first = loader
            .cancel
            .clone()
            .expect("a request holds its cancel token");
        loader.request_with_changes(&path, &dir, schema(), &[]);
        assert!(first.is_cancelled());
        let fresh = loader
            .cancel
            .clone()
            .expect("a fresh request holds its cancel token");
        assert!(!fresh.is_cancelled());
        loader.cancel();
        assert!(fresh.is_cancelled());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_errors_return_the_scene_message() {
        let dir = temp_dir("error");
        let missing = dir.join("missing.toml");
        let mut loader = SceneLoader::new();
        loader.request_with_changes(&missing, &dir, schema(), &[]);
        let error = loader
            .wait(Duration::from_secs(5))
            .expect("the missing scene reports in time")
            .expect_err("the missing scene reports an error");
        assert!(error.contains("reads no text"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }
}
