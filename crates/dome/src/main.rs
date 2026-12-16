mod validate;

use dome_app::{App, AppConfig, HeadlessConfig, SceneConfig};
use dome_project::Project;
use dome_schema::Registry;
use dome_window::WindowConfig;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "the engine runs one command: new <folder> <name>, schema, play <folder> [--debug] [--stats] [--shadow-grace <count>] [--cascade-grace <count>] [--point-grace <count>], headless <folder> --frames <count> [--debug] [--stats] [--shadow-grace <count>] [--cascade-grace <count>] [--point-grace <count>] [--record <file>] [--replay <file>] [--write <file>] [--observe <file>] [--screenshot <file>] [--width <count>] [--height <count>] [--realtime], validate <folder> [--by-path | --by-kind]";
const PLAY_WIDTH: u32 = 1280;
const PLAY_HEIGHT: u32 = 720;

enum Command {
    New {
        root: PathBuf,
        name: String,
    },
    Schema,
    Play {
        project: Project,
        debug: bool,
        stats: bool,
        shadow_grace: Option<u8>,
        cascade_grace: Option<u8>,
        point_grace: Option<u8>,
    },
    Headless {
        project: Project,
        capture: Capture,
        debug: bool,
        record: Option<PathBuf>,
        replay: Option<PathBuf>,
        writes: Option<PathBuf>,
        observe: Option<PathBuf>,
    },
    Validate {
        folder: PathBuf,
        sort: validate::DetailSort,
    },
}

struct Capture {
    screenshot: Option<PathBuf>,
    frames: u64,
    realtime: bool,
    width: u32,
    height: u32,
    stats: bool,
    shadow_grace: Option<u8>,
    cascade_grace: Option<u8>,
    point_grace: Option<u8>,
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
            shadow_grace: None,
            cascade_grace: None,
            point_grace: None,
        }
    }
}

#[derive(Debug)]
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
        Command::Schema => {
            print!("{}", Registry::default().schema().write());
        }
        Command::Play {
            project,
            debug,
            stats,
            shadow_grace,
            cascade_grace,
            point_grace,
        } => play(
            project,
            debug,
            stats,
            shadow_grace,
            cascade_grace,
            point_grace,
        )?,
        Command::Headless {
            project,
            capture,
            debug,
            record,
            replay,
            writes,
            observe,
        } => headless(project, capture, debug, record, replay, writes, observe)?,
        Command::Validate { folder, sort } => {
            let summary = validate::validate(&folder, sort).map_err(Failure::Run)?;
            println!("{summary}");
        }
    }
    Ok(())
}

fn play(
    project: Project,
    debug: bool,
    stats: bool,
    shadow_grace: Option<u8>,
    cascade_grace: Option<u8>,
    point_grace: Option<u8>,
) -> Result<(), Failure> {
    let app = App::with_config(AppConfig {
        window: WindowConfig::new(project.name(), PLAY_WIDTH, PLAY_HEIGHT),
        scene: Some(scene_of(&project)),
        debug,
        stats,
        shadow_grace,
        cascade_grace,
        point_grace,
        ..Default::default()
    })?;
    app.run()?;
    Ok(())
}

fn headless(
    project: Project,
    capture: Capture,
    debug: bool,
    record: Option<PathBuf>,
    replay: Option<PathBuf>,
    writes: Option<PathBuf>,
    observe: Option<PathBuf>,
) -> Result<(), Failure> {
    let mut app = App::with_config(AppConfig {
        scene: Some(scene_of(&project)),
        debug,
        stats: capture.stats,
        shadow_grace: capture.shadow_grace,
        cascade_grace: capture.cascade_grace,
        point_grace: capture.point_grace,
        record,
        replay: replay.clone(),
        writes,
        ..Default::default()
    })?;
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
    })?;
    if let Some(path) = observe {
        std::fs::write(&path, app.observe().write()).map_err(|error| {
            Failure::Run(format!("the run observes into {}: {error}", path.display()))
        })?;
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
        "schema" => {
            if let Some(extra) = items.next() {
                return Err(Failure::Usage(format!("schema holds no argument {extra}")));
            }
            Ok(Command::Schema)
        }
        "play" => {
            let held = flags(items)?;
            let project = open_project(&held.root)?;
            Ok(Command::Play {
                project,
                debug: held.debug,
                stats: held.stats,
                shadow_grace: held.shadow_grace,
                cascade_grace: held.cascade_grace,
                point_grace: held.point_grace,
            })
        }
        "headless" => {
            let held = headless_flags(items)?;
            let root = held
                .root
                .ok_or_else(|| Failure::Usage(String::from("headless names a project folder")))?;
            if held.record.is_some() && held.replay.is_some() {
                return Err(Failure::Usage(String::from(
                    "a headless run records or replays a journal, not both",
                )));
            }
            if held.replay.is_some() && held.held.frames != 0 {
                return Err(Failure::Usage(String::from(
                    "a replay walks the journal it reads to its end: pass no --frames",
                )));
            }
            if held.replay.is_none() && held.held.frames == 0 {
                return Err(Failure::Usage(String::from(
                    "a headless run walks a fixed number of frames: pass --frames <count>",
                )));
            }
            let project = open_project(&root)?;
            Ok(Command::Headless {
                project,
                capture: held.held,
                debug: held.debug,
                record: held.record,
                replay: held.replay,
                writes: held.writes,
                observe: held.observe,
            })
        }
        "validate" => {
            let folder = PathBuf::from(
                items
                    .next()
                    .filter(|held| !held.starts_with("--"))
                    .ok_or_else(|| Failure::Usage(String::from("validate names a folder")))?,
            );
            let mut sort = validate::DetailSort::Size;
            for extra in items {
                match extra.as_str() {
                    "--by-path" => {
                        if sort != validate::DetailSort::Size {
                            return Err(Failure::Usage(String::from(
                                "validate takes one sorting flag",
                            )));
                        }
                        sort = validate::DetailSort::Path;
                    }
                    "--by-kind" => {
                        if sort != validate::DetailSort::Size {
                            return Err(Failure::Usage(String::from(
                                "validate takes one sorting flag",
                            )));
                        }
                        sort = validate::DetailSort::Kind;
                    }
                    other => {
                        return Err(Failure::Usage(format!(
                            "validate holds no argument {other}"
                        )));
                    }
                }
            }
            Ok(Command::Validate { folder, sort })
        }
        other => Err(Failure::Usage(format!(
            "the engine holds no command {other}",
        ))),
    }
}

struct PlayFlags {
    root: PathBuf,
    debug: bool,
    stats: bool,
    shadow_grace: Option<u8>,
    cascade_grace: Option<u8>,
    point_grace: Option<u8>,
}

fn flags(mut items: impl Iterator<Item = String>) -> Result<PlayFlags, Failure> {
    let mut root = None;
    let mut debug = false;
    let mut stats = false;
    let mut shadow_grace = None;
    let mut cascade_grace = None;
    let mut point_grace = None;
    while let Some(item) = items.next() {
        match item.as_str() {
            "--debug" => debug = true,
            "--stats" => stats = true,
            "--shadow-grace" => shadow_grace = Some(grace(&mut items, "--shadow-grace")?),
            "--cascade-grace" => cascade_grace = Some(grace(&mut items, "--cascade-grace")?),
            "--point-grace" => point_grace = Some(grace(&mut items, "--point-grace")?),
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
    Ok(PlayFlags {
        root,
        debug,
        stats,
        shadow_grace,
        cascade_grace,
        point_grace,
    })
}

fn grace(items: &mut impl Iterator<Item = String>, flag: &str) -> Result<u8, Failure> {
    let value = file(items, flag)?;
    value
        .parse::<u8>()
        .map_err(|_| Failure::Usage(format!("{flag} holds {value}, which is no whole number")))
}

struct Headless {
    root: Option<PathBuf>,
    held: Capture,
    debug: bool,
    record: Option<PathBuf>,
    replay: Option<PathBuf>,
    writes: Option<PathBuf>,
    observe: Option<PathBuf>,
}

fn headless_flags(mut items: impl Iterator<Item = String>) -> Result<Headless, Failure> {
    let mut headless = Headless {
        root: None,
        held: Capture::new(),
        debug: false,
        record: None,
        replay: None,
        writes: None,
        observe: None,
    };
    while let Some(item) = items.next() {
        match item.as_str() {
            "--debug" => headless.debug = true,
            "--stats" => headless.held.stats = true,
            "--shadow-grace" => {
                headless.held.shadow_grace = Some(grace(&mut items, "--shadow-grace")?)
            }
            "--cascade-grace" => {
                headless.held.cascade_grace = Some(grace(&mut items, "--cascade-grace")?)
            }
            "--point-grace" => {
                headless.held.point_grace = Some(grace(&mut items, "--point-grace")?)
            }
            "--realtime" => headless.held.realtime = true,
            "--record" => headless.record = Some(PathBuf::from(file(&mut items, "--record")?)),
            "--replay" => headless.replay = Some(PathBuf::from(file(&mut items, "--replay")?)),
            "--write" => headless.writes = Some(PathBuf::from(file(&mut items, "--write")?)),
            "--observe" => headless.observe = Some(PathBuf::from(file(&mut items, "--observe")?)),
            "--screenshot" => {
                headless.held.screenshot = Some(PathBuf::from(file(&mut items, "--screenshot")?));
            }
            "--frames" => {
                let value = file(&mut items, "--frames")?;
                let frames = value.parse::<u64>().map_err(|_| {
                    Failure::Usage(format!("--frames holds {value}, which is no whole number"))
                })?;
                headless.held.frames = frames;
            }
            "--width" => headless.held.width = count(&mut items, "--width")?,
            "--height" => headless.held.height = count(&mut items, "--height")?,
            other if other.starts_with("--") => {
                return Err(Failure::Usage(format!("headless holds no flag {other}")));
            }
            other => {
                if headless.root.replace(PathBuf::from(other)).is_some() {
                    return Err(Failure::Usage(String::from(
                        "headless names one project folder",
                    )));
                }
            }
        }
    }
    Ok(headless)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> impl Iterator<Item = String> {
        values.iter().map(|value| String::from(*value))
    }

    #[test]
    fn play_flags_read_shadow_grace() {
        let held = flags(args(&["proj", "--shadow-grace", "0"])).unwrap();
        assert_eq!(held.shadow_grace, Some(0));
        let held = flags(args(&["proj", "--shadow-grace", "7"])).unwrap();
        assert_eq!(held.shadow_grace, Some(7));
        let held = flags(args(&["proj"])).unwrap();
        assert_eq!(held.shadow_grace, None);
        assert!(flags(args(&["proj", "--shadow-grace", "x"])).is_err());
        assert!(flags(args(&["proj", "--shadow-grace", "256"])).is_err());
        assert!(flags(args(&["proj", "--shadow-grace"])).is_err());
        let held = flags(args(&[
            "proj",
            "--shadow-grace",
            "2",
            "--cascade-grace",
            "5",
            "--point-grace",
            "9",
        ]))
        .unwrap();
        assert_eq!(
            (held.shadow_grace, held.cascade_grace, held.point_grace),
            (Some(2), Some(5), Some(9))
        );
        assert!(flags(args(&["proj", "--cascade-grace", "x"])).is_err());
        assert!(flags(args(&["proj", "--point-grace", "300"])).is_err());
    }

    #[test]
    fn validate_reads_by_path() {
        let Command::Validate { sort, .. } =
            parse(args(&["validate", "proj"])).expect("a plain validate parses")
        else {
            panic!("validate parses to a validate command");
        };
        assert_eq!(sort, validate::DetailSort::Size);
        let Command::Validate { sort, .. } =
            parse(args(&["validate", "proj", "--by-path"])).expect("a by-path validate parses")
        else {
            panic!("validate parses to a validate command");
        };
        assert_eq!(sort, validate::DetailSort::Path);
        let Command::Validate { sort, .. } =
            parse(args(&["validate", "proj", "--by-kind"])).expect("a by-kind validate parses")
        else {
            panic!("validate parses to a validate command");
        };
        assert_eq!(sort, validate::DetailSort::Kind);
        assert!(parse(args(&["validate", "proj", "--by-path", "--by-kind"])).is_err());
        assert!(parse(args(&["validate", "proj", "--by-size"])).is_err());
        assert!(parse(args(&["validate"])).is_err());
    }

    #[test]
    fn headless_flags_read_shadow_grace() {
        let capture =
            headless_flags(args(&["proj", "--frames", "3", "--shadow-grace", "5"])).unwrap();
        assert_eq!(capture.held.shadow_grace, Some(5));
        let capture = headless_flags(args(&[
            "proj",
            "--cascade-grace",
            "3",
            "--point-grace",
            "4",
        ]))
        .unwrap();
        assert_eq!(capture.held.cascade_grace, Some(3));
        assert_eq!(capture.held.point_grace, Some(4));
        let capture = headless_flags(args(&["proj", "--frames", "3"])).unwrap();
        assert_eq!(capture.held.shadow_grace, None);
        assert!(headless_flags(args(&["proj", "--shadow-grace", "-1"])).is_err());
    }

    #[test]
    fn headless_flags_read_observe() {
        let headless =
            headless_flags(args(&["proj", "--frames", "3", "--observe", "out.toml"])).unwrap();
        assert_eq!(headless.observe, Some(PathBuf::from("out.toml")));
        let headless = headless_flags(args(&["proj", "--frames", "3"])).unwrap();
        assert_eq!(headless.observe, None);
        assert!(headless_flags(args(&["proj", "--frames", "3", "--observe"])).is_err());
    }

    #[test]
    fn headless_flags_read_writes() {
        let headless =
            headless_flags(args(&["proj", "--frames", "3", "--write", "writes.toml"])).unwrap();
        assert_eq!(headless.writes, Some(PathBuf::from("writes.toml")));
        let headless = headless_flags(args(&["proj", "--frames", "3"])).unwrap();
        assert_eq!(headless.writes, None);
        assert!(headless_flags(args(&["proj", "--frames", "3", "--write"])).is_err());
    }

    #[test]
    fn schema_takes_no_argument() {
        assert!(matches!(parse(args(&["schema"])).unwrap(), Command::Schema));
        assert!(parse(args(&["schema", "extra"])).is_err());
    }
}
