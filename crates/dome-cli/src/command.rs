use crate::failure::Failure;
use crate::validate::DetailSort;
use std::path::PathBuf;

pub(crate) const USAGE: &str = "the engine runs one command: new <folder> <name>, schema, play <folder> [--debug] [--stats] [--shadow-grace <count>] [--cascade-grace <count>] [--point-grace <count>], headless <folder> --frames <count> [--debug] [--stats] [--shadow-grace <count>] [--cascade-grace <count>] [--point-grace <count>] [--record <file>] [--replay <file>] [--write <file>] [--observe <file>] [--screenshot <file>] [--width <count>] [--height <count>] [--realtime], validate <folder> [--by-path | --by-kind]";
pub(crate) const DEFAULT_WIDTH: u32 = 1280;
pub(crate) const DEFAULT_HEIGHT: u32 = 720;

pub(crate) enum Command {
    New { root: PathBuf, name: String },
    Schema,
    Play(PlayFlags),
    Headless(HeadlessCommand),
    Validate { folder: PathBuf, sort: DetailSort },
}

pub(crate) struct PlayFlags {
    pub(crate) root: PathBuf,
    pub(crate) debug: bool,
    pub(crate) stats: bool,
    pub(crate) shadow_grace: Option<u8>,
    pub(crate) cascade_grace: Option<u8>,
    pub(crate) point_grace: Option<u8>,
}

pub(crate) struct Capture {
    pub(crate) screenshot: Option<PathBuf>,
    pub(crate) frames: u64,
    pub(crate) realtime: bool,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) stats: bool,
    pub(crate) shadow_grace: Option<u8>,
    pub(crate) cascade_grace: Option<u8>,
    pub(crate) point_grace: Option<u8>,
}

impl Capture {
    fn new() -> Self {
        Self {
            screenshot: None,
            frames: 0,
            realtime: false,
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            stats: false,
            shadow_grace: None,
            cascade_grace: None,
            point_grace: None,
        }
    }
}

pub(crate) struct HeadlessCommand {
    pub(crate) root: PathBuf,
    pub(crate) capture: Capture,
    pub(crate) debug: bool,
    pub(crate) record: Option<PathBuf>,
    pub(crate) replay: Option<PathBuf>,
    pub(crate) writes: Option<PathBuf>,
    pub(crate) observe: Option<PathBuf>,
}

pub(crate) fn parse(mut items: impl Iterator<Item = String>) -> Result<Command, Failure> {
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
        "play" => Ok(Command::Play(flags(items)?)),
        "headless" => Ok(Command::Headless(headless_flags(items)?)),
        "validate" => {
            let folder = PathBuf::from(
                items
                    .next()
                    .filter(|held| !held.starts_with("--"))
                    .ok_or_else(|| Failure::Usage(String::from("validate names a folder")))?,
            );
            let mut sort = DetailSort::Size;
            for extra in items {
                match extra.as_str() {
                    "--by-path" => {
                        if sort != DetailSort::Size {
                            return Err(Failure::Usage(String::from(
                                "validate takes one sorting flag",
                            )));
                        }
                        sort = DetailSort::Path;
                    }
                    "--by-kind" => {
                        if sort != DetailSort::Size {
                            return Err(Failure::Usage(String::from(
                                "validate takes one sorting flag",
                            )));
                        }
                        sort = DetailSort::Kind;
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

fn headless_flags(mut items: impl Iterator<Item = String>) -> Result<HeadlessCommand, Failure> {
    let mut root = None;
    let mut capture = Capture::new();
    let mut debug = false;
    let mut record = None;
    let mut replay = None;
    let mut writes = None;
    let mut observe = None;
    while let Some(item) = items.next() {
        match item.as_str() {
            "--debug" => debug = true,
            "--stats" => capture.stats = true,
            "--shadow-grace" => capture.shadow_grace = Some(grace(&mut items, "--shadow-grace")?),
            "--cascade-grace" => {
                capture.cascade_grace = Some(grace(&mut items, "--cascade-grace")?)
            }
            "--point-grace" => capture.point_grace = Some(grace(&mut items, "--point-grace")?),
            "--realtime" => capture.realtime = true,
            "--record" => record = Some(PathBuf::from(file(&mut items, "--record")?)),
            "--replay" => replay = Some(PathBuf::from(file(&mut items, "--replay")?)),
            "--write" => writes = Some(PathBuf::from(file(&mut items, "--write")?)),
            "--observe" => observe = Some(PathBuf::from(file(&mut items, "--observe")?)),
            "--screenshot" => {
                capture.screenshot = Some(PathBuf::from(file(&mut items, "--screenshot")?));
            }
            "--frames" => {
                let value = file(&mut items, "--frames")?;
                capture.frames = value.parse::<u64>().map_err(|_| {
                    Failure::Usage(format!("--frames holds {value}, which is no whole number"))
                })?;
            }
            "--width" => capture.width = count(&mut items, "--width")?,
            "--height" => capture.height = count(&mut items, "--height")?,
            other if other.starts_with("--") => {
                return Err(Failure::Usage(format!("headless holds no flag {other}")));
            }
            other => {
                if root.replace(PathBuf::from(other)).is_some() {
                    return Err(Failure::Usage(String::from(
                        "headless names one project folder",
                    )));
                }
            }
        }
    }
    let root =
        root.ok_or_else(|| Failure::Usage(String::from("headless names a project folder")))?;
    if record.is_some() && replay.is_some() {
        return Err(Failure::Usage(String::from(
            "a headless run records or replays a journal, not both",
        )));
    }
    if replay.is_some() && capture.frames != 0 {
        return Err(Failure::Usage(String::from(
            "a replay walks the journal it reads to its end: pass no --frames",
        )));
    }
    if replay.is_none() && capture.frames == 0 {
        return Err(Failure::Usage(String::from(
            "a headless run walks a fixed number of frames: pass --frames <count>",
        )));
    }
    Ok(HeadlessCommand {
        root,
        capture,
        debug,
        record,
        replay,
        writes,
        observe,
    })
}

fn file(items: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, Failure> {
    items
        .next()
        .ok_or_else(|| Failure::Usage(format!("{flag} names a file")))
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
        assert_eq!(sort, DetailSort::Size);
        let Command::Validate { sort, .. } =
            parse(args(&["validate", "proj", "--by-path"])).expect("a by-path validate parses")
        else {
            panic!("validate parses to a validate command");
        };
        assert_eq!(sort, DetailSort::Path);
        let Command::Validate { sort, .. } =
            parse(args(&["validate", "proj", "--by-kind"])).expect("a by-kind validate parses")
        else {
            panic!("validate parses to a validate command");
        };
        assert_eq!(sort, DetailSort::Kind);
        assert!(parse(args(&["validate", "proj", "--by-path", "--by-kind"])).is_err());
        assert!(parse(args(&["validate", "proj", "--by-size"])).is_err());
        assert!(parse(args(&["validate"])).is_err());
    }

    #[test]
    fn headless_flags_read_shadow_grace() {
        let capture =
            headless_flags(args(&["proj", "--frames", "3", "--shadow-grace", "5"])).unwrap();
        assert_eq!(capture.capture.shadow_grace, Some(5));
        let capture = headless_flags(args(&[
            "proj",
            "--cascade-grace",
            "3",
            "--point-grace",
            "4",
            "--frames",
            "3",
        ]))
        .unwrap();
        assert_eq!(capture.capture.cascade_grace, Some(3));
        assert_eq!(capture.capture.point_grace, Some(4));
        let capture = headless_flags(args(&["proj", "--frames", "3"])).unwrap();
        assert_eq!(capture.capture.shadow_grace, None);
        assert!(headless_flags(args(&["proj", "--frames", "3", "--shadow-grace", "-1"])).is_err());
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

    #[test]
    fn parsing_names_project_folders_without_opening_them() {
        let Command::Play(held) =
            parse(args(&["play", "missing"])).expect("play parses without opening its project")
        else {
            panic!("play parses to a play command");
        };
        assert_eq!(held.root, PathBuf::from("missing"));
        let Command::Headless(held) = parse(args(&["headless", "missing", "--frames", "1"]))
            .expect("headless parses without opening its project")
        else {
            panic!("headless parses to a headless command");
        };
        assert_eq!(held.root, PathBuf::from("missing"));
    }
}
