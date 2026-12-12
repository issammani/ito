//! Command-line interface for Ito.

mod adapter;
mod command;
mod image;

use std::env;
use std::process::ExitCode;

use command::Command;

fn main() -> ExitCode {
    let result = Command::parse(env::args_os().skip(1)).and_then(|command| command.execute());

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ito: {error}");
            ExitCode::FAILURE
        }
    }
}
