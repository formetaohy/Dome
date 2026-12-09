mod validate;

use dome_app::{App, AppConfig, HeadlessConfig, SceneConfig};
use dome_project::Project;
use dome_window::WindowConfig;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "the engine runs one command: new <folder> <name>, play <folder> [--debug] [--stats], headless <folder> --frames <count> [--debug] [--stats] [--record <file>] [--replay <file>] [--screenshot <file>] [--width <count>] [--height <count>] [--realtime], validate <folder>";
const PLAY_WIDTH: u32 = 1280;
const PLAY_HEIGHT: u32 = 720;

enum Command {
    New {
        root: PathBuf,
        name: String,
    },
    Play {
        project: Project,
        debug: bool,
        stats: bool,
    },
    Headless {
        project: Project,
        capture: Capture,
        debug: bool,
        record: Option<PathBuf>,
        replay: Option<PathBuf>,
    },
    Validate {
        folder: PathBuf,
    },
}

struct Capture {
    screenshot: Option<PathBuf>,
    frames: u64,
    realtime: bool,
    width: u32,
    height: u32,
    stats: bool,
}

impl Capture {
    fn new() -> Self {
        Self {
            screenshot: None,
            frames: 0,
            realtime: false,
            width: PLAY_WIDTH,
            height: PLAY_HEIGHT,
            stats: false,
        }
    }
}

enum Failure {
    Usage(String),
    Run(String),
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self::Run(message)
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::Usage(message)) => {
            eprintln!("{message}");
            ExitCode::from(2)
        }
        Err(Failure::Run(message)) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Failure> {
    match parse(std::env::args().skip(1))? {
        Command::New { root, name } => {
            let project = Project::create(&root, &name).map_err(Failure::Run)?;
            println!("{}", project.root().display());
        }
        Command::Play {
            project,
            debug,
            stats,
        } => play(project, debug, stats)?,
        Command::Headless {
            project,
            capture,
            debug,
            record,
            replay,
        } => headless(project, capture, debug, record, replay)?,
        Command::Validate { folder } => {
            let summary = validate::validate(&folder).map_err(Failure::Run)?;
            println!("{summary}");
        }
    }
    Ok(())
}

fn play(project: Project, debug: bool, stats: bool) -> Result<(), Failure> {
    let app = App::with_config(AppConfig {
        window: WindowConfig::new(project.name(), PLAY_WIDTH, PLAY_HEIGHT),
        scene: Some(scene_of(&project)),
        debug,
        stats,
        ..Default::default()
    });
    match app.run() {
        Some(error) => Err(Failure::Run(error)),
        None => Ok(()),
    }
}

fn headless(
    project: Project,
    capture: Capture,
    debug: bool,
    record: Option<PathBuf>,
    replay: Option<PathBuf>,
) -> Result<(), Failure> {
    let mut app = App::with_config(AppConfig {
        scene: Some(scene_of(&project)),
        debug,
        stats: capture.stats,
        record,
        replay: replay.clone(),
        ..Default::default()
    });
    let shot = app.run_headless(HeadlessConfig {
        width: capture.width,
        height: capture.height,
        frames: match replay {
            Some(_) => None,
            None => Some(capture.frames),
        },
        realtime: capture.realtime,
        screenshot: capture.screenshot.is_some(),
        ..Default::default()
    });
    if let Some(error) = app.reload_error() {
        return Err(Failure::Run(String::from(error)));
    }
    if let Some(path) = capture.screenshot {
        let png = shot.ok_or_else(|| {
            Failure::Run(format!(
                "a headless run of {} frames captures no frame",
                capture.frames,
            ))
        })?;
        std::fs::write(&path, png)
            .map_err(|error| Failure::Run(format!("the run writes {}: {error}", path.display())))?;
    }
    Ok(())
}

fn scene_of(project: &Project) -> SceneConfig {
    SceneConfig {
        path: project.entry(),
        root: project.root().to_path_buf(),
    }
}

fn parse(mut items: impl Iterator<Item = String>) -> Result<Command, Failure> {
    let command = items
        .next()
        .ok_or_else(|| Failure::Usage(String::from(USAGE)))?;
    match command.as_str() {
        "new" => {
            let root =
                PathBuf::from(items.next().ok_or_else(|| {
                    Failure::Usage(String::from("new names the folder it creates"))
                })?);
            let name = items
                .next()
                .ok_or_else(|| Failure::Usage(String::from("new names the project it creates")))?;
            if let Some(extra) = items.next() {
                return Err(Failure::Usage(format!("new holds no argument {extra}")));
            }
            Ok(Command::New { root, name })
        }
        "play" => {
            let (root, debug, stats) = flags(items)?;
            let project = open_project(&root)?;
            Ok(Command::Play {
                project,
                debug,
                stats,
            })
        }
        "headless" => {
            let (capture, debug, record, replay) = headless_flags(items)?;
            let root = capture
                .root
                .ok_or_else(|| Failure::Usage(String::from("headless names a project folder")))?;
            if record.is_some() && replay.is_some() {
                return Err(Failure::Usage(String::from(
                    "a headless run records or replays a journal, not both",
                )));
            }
            if replay.is_some() && capture.held.frames != 0 {
                return Err(Failure::Usage(String::from(
                    "a replay walks the journal it reads to its end: pass no --frames",
                )));
            }
            if replay.is_none() && capture.held.frames == 0 {
                return Err(Failure::Usage(String::from(
                    "a headless run walks a fixed number of frames: pass --frames <count>",
                )));
            }
            let project = open_project(&root)?;
            Ok(Command::Headless {
                project,
                capture: capture.held,
                debug,
                record,
                replay,
            })
        }
        "validate" => {
            let folder = PathBuf::from(
                items
                    .next()
                    .ok_or_else(|| Failure::Usage(String::from("validate names a folder")))?,
            );
            if let Some(extra) = items.next() {
                return Err(Failure::Usage(format!(
                    "validate holds no argument {extra}"
                )));
            }
            Ok(Command::Validate { folder })
        }
        other => Err(Failure::Usage(format!(
            "the engine holds no command {other}",
        ))),
    }
}

fn flags(items: impl Iterator<Item = String>) -> Result<(PathBuf, bool, bool), Failure> {
    let mut root = None;
    let mut debug = false;
    let mut stats = false;
    for item in items {
        match item.as_str() {
            "--debug" => debug = true,
            "--stats" => stats = true,
            other if other.starts_with("--") => {
                return Err(Failure::Usage(format!("play holds no flag {other}")));
            }
            other => {
                if root.replace(PathBuf::from(other)).is_some() {
                    return Err(Failure::Usage(String::from(
                        "play names one project folder",
                    )));
                }
            }
        }
    }
    let root = root.ok_or_else(|| Failure::Usage(String::from("play names a project folder")))?;
    Ok((root, debug, stats))
}

struct Headless {
    root: Option<PathBuf>,
    held: Capture,
}

fn headless_flags(
    mut items: impl Iterator<Item = String>,
) -> Result<(Headless, bool, Option<PathBuf>, Option<PathBuf>), Failure> {
    let mut capture = Headless {
        root: None,
        held: Capture::new(),
    };
    let mut debug = false;
    let mut record = None;
    let mut replay = None;
    while let Some(item) = items.next() {
        match item.as_str() {
            "--debug" => debug = true,
            "--stats" => capture.held.stats = true,
            "--realtime" => capture.held.realtime = true,
            "--record" => record = Some(PathBuf::from(file(&mut items, "--record")?)),
            "--replay" => replay = Some(PathBuf::from(file(&mut items, "--replay")?)),
            "--screenshot" => {
                capture.held.screenshot = Some(PathBuf::from(file(&mut items, "--screenshot")?));
            }
            "--frames" => {
                let value = file(&mut items, "--frames")?;
                let frames = value.parse::<u64>().map_err(|_| {
                    Failure::Usage(format!("--frames holds {value}, which is no whole number"))
                })?;
                capture.held.frames = frames;
            }
            "--width" => capture.held.width = count(&mut items, "--width")?,
            "--height" => capture.held.height = count(&mut items, "--height")?,
            other if other.starts_with("--") => {
                return Err(Failure::Usage(format!("headless holds no flag {other}")));
            }
            other => {
                if capture.root.replace(PathBuf::from(other)).is_some() {
                    return Err(Failure::Usage(String::from(
                        "headless names one project folder",
                    )));
                }
            }
        }
    }
    Ok((capture, debug, record, replay))
}

fn file(items: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, Failure> {
    items
        .next()
        .ok_or_else(|| Failure::Usage(format!("{flag} names a file")))
}

fn open_project(root: &PathBuf) -> Result<Project, Failure> {
    Project::open(root).map_err(Failure::Run)
}

fn count(items: &mut impl Iterator<Item = String>, flag: &str) -> Result<u32, Failure> {
    let value = file(items, flag)?;
    let count = value
        .parse::<u32>()
        .map_err(|_| Failure::Usage(format!("{flag} holds {value}, which is no whole number")))?;
    if count == 0 {
        return Err(Failure::Usage(format!("{flag} holds a count of no pixel")));
    }
    Ok(count)
}
