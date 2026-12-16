use crate::command::{Command, parse};
use crate::failure::Failure;
use crate::headless;
use crate::play;
use crate::project::Project;
use crate::validate;
use dome_schema::Registry;
use std::process::ExitCode;

pub fn run(items: impl IntoIterator<Item = String>) -> ExitCode {
    match execute(parse(items.into_iter())) {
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

fn execute(parsed: Result<Command, Failure>) -> Result<(), Failure> {
    match parsed? {
        Command::New { root, name } => {
            let project = Project::create(&root, &name).map_err(Failure::Run)?;
            println!("{}", project.root().display());
        }
        Command::Schema => print!("{}", Registry::default().schema().write()),
        Command::Play(flags) => play::run(flags)?,
        Command::Headless(command) => headless::run(command)?,
        Command::Validate { folder, sort } => {
            let summary = validate::validate(&folder, sort).map_err(Failure::Run)?;
            println!("{summary}");
        }
    }
    Ok(())
}
