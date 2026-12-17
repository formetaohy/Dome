use crate::host::Hosts;
use ambra_bytecode::Module;
use ambra_syntax::{Diagnostic, Program, Sources};
use std::fmt;
use std::path::{Path, PathBuf};

const EXTENSION: &str = "ama";

pub enum ScriptError {
    Read {
        path: PathBuf,
        error: std::io::Error,
    },
    Check(Diagnostic),
}

impl fmt::Display for ScriptError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, error } => {
                write!(
                    formatter,
                    "the ambra script {} reads: {error}",
                    path.display()
                )
            }
            Self::Check(diagnostic) => diagnostic.fmt(formatter),
        }
    }
}

impl fmt::Debug for ScriptError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

impl std::error::Error for ScriptError {}

impl From<Diagnostic> for ScriptError {
    fn from(diagnostic: Diagnostic) -> Self {
        Self::Check(diagnostic)
    }
}

pub fn compile(name: &str, source: &str, hosts: &Hosts) -> Result<Module, Diagnostic> {
    let mut sources = Sources::new();
    sources.add(name, source);
    assemble(sources, hosts)
}

pub fn compile_folder(root: &Path, hosts: &Hosts) -> Result<Module, ScriptError> {
    let mut sources = Sources::new();
    for path in files(root)? {
        let text = std::fs::read_to_string(&path).map_err(|error| ScriptError::Read {
            path: path.clone(),
            error,
        })?;
        let name = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        sources.add(name, text);
    }
    assemble(sources, hosts).map_err(ScriptError::Check)
}

fn assemble(sources: Sources, hosts: &Hosts) -> Result<Module, Diagnostic> {
    let program = Program::parse(sources)?;
    let checked = ambra_semantic::check(&program, &hosts.signatures(), &hosts.event_signatures())?;
    ambra_compiler::compile(&program, &checked)
}

fn files(root: &Path) -> Result<Vec<PathBuf>, ScriptError> {
    let mut files = Vec::new();
    collect(root, 0, &mut files)?;
    files.sort();
    Ok(files)
}

fn collect(folder: &Path, depth: usize, out: &mut Vec<PathBuf>) -> Result<(), ScriptError> {
    const MAX_DEPTH: usize = 32;
    if depth > MAX_DEPTH {
        return Err(ScriptError::Read {
            path: folder.to_path_buf(),
            error: std::io::Error::other(format!(
                "the scripts folder nests beyond {MAX_DEPTH} levels"
            )),
        });
    }
    let read = |error: std::io::Error| ScriptError::Read {
        path: folder.to_path_buf(),
        error,
    };
    let directory = match std::fs::read_dir(folder) {
        Ok(directory) => directory,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && depth == 0 => {
            return Ok(());
        }
        Err(error) => return Err(read(error)),
    };
    let mut entries = directory
        .map(|entry| entry.map(|entry| entry.path()).map_err(read))
        .collect::<Result<Vec<_>, _>>()?;
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect(&path, depth + 1, out)?;
        } else if path.is_file() && path.extension().is_some_and(|kind| kind == EXTENSION) {
            out.push(path);
        }
    }
    Ok(())
}
