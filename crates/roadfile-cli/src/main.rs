//! `roadfile`: builds road files from OpenStreetMap extracts, checks them and serves them.

mod args;
mod build;
mod check;
mod places;
mod serve;

use std::process::ExitCode;

const HELP: &str = "\
Builds and tests road files: driving routes from one static file.

usage: roadfile <command> ...

commands:
  build    make a road file from an OpenStreetMap extract
  places   list the named places of an extract, for searching
  check    compute many routes from a road file on this computer
  serve    serve a folder like GitHub Pages does, for trying things out

`roadfile <command> --help` explains a command.
";

/// What went wrong, and whether the command line was the reason.
pub enum Failure {
    Usage(String),
    Other(String),
}

/// Mistakes in the arguments are plain texts, so `?` turns those into usage errors.
impl From<String> for Failure {
    fn from(message: String) -> Failure {
        Failure::Usage(message)
    }
}

/// Takes the words after the name of the command.
type Command = fn(&[String]) -> Result<(), Failure>;

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, rest)) = words.split_first() else {
        eprint!("{HELP}");
        return ExitCode::from(2);
    };
    let (help, run): (&str, Command) = match command.as_str() {
        "build" => (build::HELP, build::run),
        "places" => (places::HELP, places::run),
        "check" => (check::HELP, check::run),
        "serve" => (serve::HELP, serve::run),
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            return ExitCode::SUCCESS;
        }
        other => {
            eprintln!("roadfile: unknown command {other}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    if rest.iter().any(|word| word == "--help" || word == "-h") {
        print!("{help}");
        return ExitCode::SUCCESS;
    }
    match run(rest) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::Usage(message)) => {
            eprintln!(
                "roadfile {command}: {message}\n`roadfile {command} --help` explains the options."
            );
            ExitCode::from(2)
        }
        Err(Failure::Other(message)) => {
            eprintln!("roadfile {command}: {message}");
            ExitCode::FAILURE
        }
    }
}
