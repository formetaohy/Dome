mod worker;

use dome_scene::Scene;
use notify::Event;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub scene: bool,
    pub prefab: bool,
    pub model: bool,
    pub asset: bool,
}

impl Change {
    pub fn any(self) -> bool {
        self.scene || self.prefab || self.model || self.asset
    }

    pub fn absorb(&mut self, other: Self) {
        self.scene |= other.scene;
        self.prefab |= other.prefab;
        self.model |= other.model;
        self.asset |= other.asset;
    }
}

#[derive(Clone, Debug)]
pub struct Report {
    pub change: Change,
    pub errors: Option<Vec<String>>,
    pub paths: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Scene,
    Prefab,
    Model(String),
    Asset,
}

impl Kind {
    fn change(&self) -> Change {
        let mut change = Change::default();
        match self {
            Self::Scene => change.scene = true,
            Self::Prefab => change.prefab = true,
            Self::Model(_) => change.model = true,
            Self::Asset => change.asset = true,
        }
        change
    }
}

enum Message {
    Set(BTreeMap<PathBuf, Kind>),
    Adopt(PathBuf),
    Event(notify::Result<Event>),
    Flush(Sender<()>),
    Stop,
}

pub struct Watch {
    path: PathBuf,
    commands: Option<Sender<Message>>,
    reports: Receiver<Report>,
    worker: Option<JoinHandle<()>>,
}

impl Watch {
    pub fn new(scene: &Path, root: &Scene, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (commands, requests) = channel();
        let (reports, received) = channel();
        let worker = worker::spawn(
            requests,
            commands.clone(),
            reports,
            Arc::new(wake),
            root.root().to_path_buf(),
        );
        let mut watch = Self {
            path: scene.to_path_buf(),
            commands: Some(commands),
            reports: received,
            worker: Some(worker),
        };
        watch.renew(root);
        watch.flush();
        watch
    }

    pub fn renew(&mut self, root: &Scene) {
        let mut desired = BTreeMap::new();
        desired.insert(self.path.clone(), Kind::Scene);
        for prefab in root.prefabs() {
            desired.insert(root.prefab(prefab), Kind::Prefab);
        }
        for image in root.images() {
            if let Some(path) = image.source.path() {
                desired.insert(root.asset(path), Kind::Asset);
            }
        }
        for sound in root.sounds() {
            desired.insert(root.asset(&sound.path), Kind::Asset);
        }
        for environment in root.environments() {
            if let Some(path) = environment.panorama() {
                desired.insert(root.asset(path), Kind::Asset);
            }
        }
        for model in root.models() {
            desired.insert(root.asset(&model.path), Kind::Model(model.id.clone()));
        }
        self.send(Message::Set(desired));
    }

    pub fn adopt(&mut self, path: &Path) {
        self.send(Message::Adopt(path.to_path_buf()));
    }

    pub fn changed(&mut self) -> Option<Report> {
        if self.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            let worker = self
                .worker
                .take()
                .expect("a finished watcher holds its thread");
            match worker.join() {
                Ok(()) => panic!("the file watcher thread stops before its watch stops"),
                Err(payload) => std::panic::resume_unwind(payload),
            }
        }
        let mut report: Option<Report> = None;
        while let Ok(held) = self.reports.try_recv() {
            let merged = report.get_or_insert(Report {
                change: Change::default(),
                errors: None,
                paths: Vec::new(),
            });
            merged.change.absorb(held.change);
            merged.paths.extend(held.paths);
            if let Some(held) = held.errors {
                merged.errors.get_or_insert_with(Vec::new).extend(held);
            }
        }
        report
    }

    fn send(&self, message: Message) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(message);
        }
    }

    fn flush(&self) {
        let (flushed, ready) = channel();
        self.send(Message::Flush(flushed));
        let _ = ready.recv();
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.send(Message::Stop);
        self.commands = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
