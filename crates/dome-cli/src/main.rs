use std::process::ExitCode;

fn main() -> ExitCode {
    dome_cli::run(std::env::args().skip(1))
}
