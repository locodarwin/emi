use std::process::ExitCode;

use emi::app::{App, ArgsAction, run};
use emi::core::config;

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
        ArgsAction::Open {
            paths,
            keymap,
            theme,
        } => {
            // A missing config file is not an error; a broken one is, and it
            // says which file and which key so it can actually be fixed.
            let mut settings = match config::load() {
                Ok(settings) => settings,
                Err(err) => {
                    eprintln!("{}: {err}", env!("CARGO_PKG_NAME"));
                    return ExitCode::FAILURE;
                }
            };
            // The flag wins over the environment, which wins over the file:
            // flag > EMI_KEYMAP > config file > built-in default. The flag has
            // to win or it is not a flag.
            let env_keymap = std::env::var("EMI_KEYMAP").ok();
            settings.keymap =
                match config::resolve_keymap(keymap, env_keymap.as_deref(), settings.keymap) {
                    Ok(resolved) => resolved,
                    Err(err) => {
                        eprintln!("{}: {err}", env!("CARGO_PKG_NAME"));
                        return ExitCode::FAILURE;
                    }
                };
            // Same precedence as the keymap: the flag wins.
            if let Some(theme) = theme {
                settings.theme = theme;
            }
            let mut app = match App::open_many_with(&paths, settings) {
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
