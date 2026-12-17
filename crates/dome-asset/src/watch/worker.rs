use super::{Change, Kind, Message, Report};
use crate::digest::Digest;
use dome_gltf::{Model, ModelSources};
use dome_scene::Folder;
use notify::{Event, RecursiveMode, Watcher};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const QUIET: Duration = Duration::from_millis(60);
const IDLE: Duration = Duration::from_secs(3600);
const EXTENSION: &str = "ama";

struct Tracked {
    kind: Kind,
    digest: Option<Digest>,
    dependencies: Result<ModelSources, String>,
}

impl Tracked {
    fn new(kind: Kind, path: &Path) -> Self {
        let (digest, dependencies) = scan(path, &kind);
        Self {
            kind,
            digest,
            dependencies,
        }
    }

    fn refresh(&mut self, path: &Path) {
        let (digest, dependencies) = scan(path, &self.kind);
        self.digest = digest;
        self.dependencies = dependencies;
    }
}

fn scan(path: &Path, kind: &Kind) -> (Option<Digest>, Result<ModelSources, String>) {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            let message = format!("{} reads no bytes: {error}", path.display());
            let dependencies = match kind {
                Kind::Model(_) => Err(message),
                _ => Ok(ModelSources::default()),
            };
            return (None, dependencies);
        }
    };
    let digest = Digest::of(&bytes);
    let dependencies = match kind {
        Kind::Model(_) => Model::sources(&bytes, path),
        _ => Ok(ModelSources::default()),
    };
    (Some(digest), dependencies)
}

pub(super) fn spawn(
    requests: Receiver<Message>,
    commands: Sender<Message>,
    reports: Sender<Report>,
    wake: Arc<dyn Fn() + Send + Sync>,
    project: PathBuf,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name(String::from("dome watch"))
        .spawn(move || {
            Worker {
                requests,
                commands,
                reports,
                wake,
                project,
                files: BTreeMap::new(),
                desired: BTreeMap::new(),
                watched: BTreeSet::new(),
                derived: BTreeSet::new(),
                dirty: BTreeSet::new(),
                settle: None,
                watcher: None,
                watch_errors: Vec::new(),
                dependency_errors: Vec::new(),
                sent: Vec::new(),
            }
            .run()
        })
        .expect("the file watcher thread spawns")
}

struct Worker {
    requests: Receiver<Message>,
    commands: Sender<Message>,
    reports: Sender<Report>,
    wake: Arc<dyn Fn() + Send + Sync>,
    project: PathBuf,
    files: BTreeMap<PathBuf, Tracked>,
    desired: BTreeMap<PathBuf, Kind>,
    watched: BTreeSet<PathBuf>,
    derived: BTreeSet<PathBuf>,
    dirty: BTreeSet<PathBuf>,
    settle: Option<Instant>,
    watcher: Option<notify::RecommendedWatcher>,
    watch_errors: Vec<String>,
    dependency_errors: Vec<String>,
    sent: Vec<String>,
}

impl Worker {
    fn run(mut self) {
        self.watch();
        loop {
            let timeout = match self.settle {
                Some(at) => at.saturating_duration_since(Instant::now()),
                None => IDLE,
            };
            match self.requests.recv_timeout(timeout) {
                Ok(Message::Set(desired)) => self.set(desired),
                Ok(Message::Event(event)) => self.observe(event),
                Ok(Message::Flush(flushed)) => {
                    let _ = flushed.send(());
                }
                Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self.settle.is_some_and(|at| Instant::now() >= at) {
                self.settle = None;
                self.settle_now();
            }
        }
    }

    fn watch(&mut self) {
        let commands = self.commands.clone();
        let config = notify::Config::default().with_event_kinds(notify::EventKindMask::CORE);
        let watcher = notify::RecommendedWatcher::new(
            move |result: notify::Result<Event>| {
                let _ = commands.send(Message::Event(result));
            },
            config,
        );
        let mut watcher = match watcher {
            Ok(watcher) => watcher,
            Err(error) => {
                self.fail(format!(
                    "the file watcher of {} opens: {error}",
                    self.project.display(),
                ));
                return;
            }
        };
        match watcher.watch(&self.project, RecursiveMode::Recursive) {
            Ok(()) => {
                self.watched.insert(self.project.clone());
                self.watcher = Some(watcher);
            }
            Err(error) => self.fail(format!(
                "the file watcher of {} watches: {error}",
                self.project.display(),
            )),
        }
    }

    fn fail(&mut self, message: String) {
        self.watch_errors.push(message);
        self.publish(Change::default(), Vec::new());
    }

    fn set(&mut self, mut desired: BTreeMap<PathBuf, Kind>) {
        self.scripts(&mut desired);
        for (path, kind) in &desired {
            match self.files.get_mut(path) {
                Some(tracked) => {
                    if tracked.kind != *kind {
                        tracked.kind = kind.clone();
                        tracked.refresh(path);
                    }
                }
                None => {
                    self.files
                        .insert(path.clone(), Tracked::new(kind.clone(), path));
                }
            }
        }
        self.desired = desired;
        self.reexpand();
        self.publish(Change::default(), Vec::new());
    }

    fn scripts(&self, desired: &mut BTreeMap<PathBuf, Kind>) {
        collect_scripts(&self.project.join(Folder::Script.name()), 0, desired);
    }

    fn reexpand(&mut self) {
        let derived = self.expand();
        let desired = &self.desired;
        let dirty = &self.dirty;
        self.files.retain(|path, _| {
            desired.contains_key(path) || derived.contains(path) || dirty.contains(path)
        });
        for path in &derived {
            if !self.files.contains_key(path) {
                self.files
                    .insert(path.clone(), Tracked::new(Kind::Asset, path));
            }
        }
        self.derived = derived;
        self.outside();
    }

    fn expand(&mut self) -> BTreeSet<PathBuf> {
        let mut derived = BTreeSet::new();
        let mut errors = Vec::new();
        for tracked in self.files.values() {
            let Kind::Model(id) = &tracked.kind else {
                continue;
            };
            let sources = match &tracked.dependencies {
                Ok(sources) => sources,
                Err(error) => {
                    errors.push(format!("the model {id} is read: {error}"));
                    continue;
                }
            };
            for dependency in sources.paths() {
                let inside = dependency
                    .strip_prefix(&self.project)
                    .is_ok_and(|relative| Folder::Asset.holds(relative));
                if inside {
                    derived.insert(dependency.to_path_buf());
                } else {
                    errors.push(format!(
                        "the model {id} reads {} outside the assets folder",
                        dependency.display(),
                    ));
                }
            }
        }
        self.dependency_errors = errors;
        derived
    }

    fn outside(&mut self) {
        let Some(watcher) = &mut self.watcher else {
            return;
        };
        for path in self.files.keys() {
            let Some(parent) = path.parent() else {
                continue;
            };
            if parent.starts_with(&self.project) || !self.watched.insert(parent.to_path_buf()) {
                continue;
            }
            if let Err(error) = watcher.watch(parent, RecursiveMode::NonRecursive) {
                let message = format!("the file watcher of {} watches: {error}", parent.display(),);
                if !self.watch_errors.contains(&message) {
                    self.watch_errors.push(message);
                }
            }
        }
    }

    fn observe(&mut self, event: notify::Result<Event>) {
        let event = match event {
            Ok(event) => event,
            Err(error) => {
                let message = format!(
                    "the file watcher of {} reports: {error}",
                    self.project.display(),
                );
                if !self.watch_errors.contains(&message) {
                    self.watch_errors.push(message);
                }
                self.dirty.extend(self.files.keys().cloned());
                self.settle = Some(Instant::now() + QUIET);
                return;
            }
        };
        for path in event.paths {
            if is_script(&path) && !self.files.contains_key(&path) {
                let mut fresh = Tracked::new(Kind::Script, &path);
                fresh.digest = None;
                self.files.insert(path.clone(), fresh);
            }
            if self.files.contains_key(&path) {
                self.dirty.insert(path);
                continue;
            }
            let under = self
                .files
                .keys()
                .filter(|tracked| tracked.starts_with(&path))
                .cloned()
                .collect::<Vec<_>>();
            self.dirty.extend(under);
        }
        let missing = self
            .files
            .iter()
            .filter(|(_, tracked)| tracked.digest.is_none())
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        self.dirty.extend(missing);
        if !self.dirty.is_empty() {
            self.settle = Some(Instant::now() + QUIET);
        }
    }

    fn settle_now(&mut self) {
        let mut change = Change::default();
        let mut paths = Vec::new();
        let mut moved = false;
        for path in std::mem::take(&mut self.dirty) {
            let Some(tracked) = self.files.get_mut(&path) else {
                continue;
            };
            let before = tracked.digest;
            tracked.refresh(&path);
            if tracked.digest == before {
                continue;
            }
            moved |= matches!(tracked.kind, Kind::Model(_));
            change.absorb(tracked.kind.change());
            paths.push(path);
        }
        if moved {
            self.reexpand();
        }
        self.publish(change, paths);
    }

    fn publish(&mut self, change: Change, paths: Vec<PathBuf>) {
        let errors = self
            .watch_errors
            .iter()
            .chain(&self.dependency_errors)
            .cloned()
            .collect::<Vec<_>>();
        let fresh = if errors == self.sent {
            None
        } else {
            self.sent = errors.clone();
            Some(errors)
        };
        if !change.any() && fresh.is_none() && paths.is_empty() {
            return;
        }
        let _ = self.reports.send(Report {
            change,
            errors: fresh,
            paths,
        });
        (self.wake)();
    }
}

fn collect_scripts(folder: &Path, depth: usize, desired: &mut BTreeMap<PathBuf, Kind>) {
    const MAX_DEPTH: usize = 32;
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_scripts(&path, depth + 1, desired);
        } else if is_script(&path) {
            desired.insert(path, Kind::Script);
        }
    }
}

fn is_script(path: &Path) -> bool {
    path.is_file() && path.extension().is_some_and(|kind| kind == EXTENSION)
}
