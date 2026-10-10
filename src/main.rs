use std::process::ExitCode;

use emi::app::{App, ArgsAction, run};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match emi::app::resolve_args(&args) {
        ArgsAction::Version => {
            println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        ArgsAction::Usage => {
            print!("{}", emi::app::usage());
            ExitCode::SUCCESS
        }
        ArgsAction::Open { paths, keymap } => {
            let mut app = match App::open_many_with(&paths, keymap) {
                Ok(app) => app,
                Err(err) => {
                    eprintln!("{}: {err}", env!("CARGO_PKG_NAME"));
                    return ExitCode::FAILURE;
                }
            };
            match run(&mut app) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("{}: {err}", env!("CARGO_PKG_NAME"));
                    ExitCode::FAILURE
                }
            }
        }
    }
}
