use std::path::PathBuf;
use std::process::ExitCode;

use emi::app::{App, ArgsAction, run};
use emi::command::Command;
use emi::core::config;
use emi::core::config::Session;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let action = emi::app::resolve_args(&args);
    // A restored session is opened like a command line - the files it names
    // are the paths - and then applied over the workspace, which is what puts
    // the cursors, the scroll and the splits back.
    let mut restoring: Option<Session> = None;
    let paths: Vec<PathBuf> = match &action {
        ArgsAction::Open { paths, .. } => paths.clone(),
        ArgsAction::Restore => {
            // No arguments means "pick up where I left off". With no session,
            // or one whose files have all gone, there is nothing to pick up
            // and usage is the honest answer.
            let Some(path) = config::session_path() else {
                print!("{}", emi::app::usage());
                return ExitCode::SUCCESS;
            };
            let session = match config::load_session(&path) {
                Ok(Some(session)) => session,
                Ok(None) => {
                    print!("{}", emi::app::usage());
                    return ExitCode::SUCCESS;
                }
                Err(err) => {
                    eprintln!("{}: {err}", env!("CARGO_PKG_NAME"));
                    return ExitCode::FAILURE;
                }
            };
            // The first file that still opens is enough to build a workspace
            // on; the restore itself opens the rest, and reports the ones it
            // could not.
            let Some(first) = session.files.iter().find(|path| path.is_file()) else {
                print!("{}", emi::app::usage());
                return ExitCode::SUCCESS;
            };
            let first = vec![first.clone()];
            restoring = Some(session);
            first
        }
        ArgsAction::Version => {
            println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        ArgsAction::Usage => {
            print!("{}", emi::app::usage());
            return ExitCode::SUCCESS;
        }
    };

    // A missing config file is not an error; a broken one is, and it says
    // which file and which key so it can actually be fixed.
    let mut settings = match config::load() {
        Ok(settings) => settings,
        Err(err) => {
            eprintln!("{}: {err}", env!("CARGO_PKG_NAME"));
            return ExitCode::FAILURE;
        }
    };
    // The command names in the bindings are checked here rather than in
    // `core`, which does not know the command table. A name that matches
    // nothing is reported now; left alone it would be a key that loads
    // cleanly and then does nothing when pressed.
    if let Some(bindings) = &settings.keys
        && let Some(err) = config::unknown_command(bindings, &Command::names())
    {
        eprintln!("{}: {err}", env!("CARGO_PKG_NAME"));
        return ExitCode::FAILURE;
    }
    // The flag wins over the environment, which wins over the file:
    // flag > EMI_KEYMAP > config file > built-in default.
    let env_keymap = std::env::var("EMI_KEYMAP").ok();
    settings.keymap = match config::resolve_keymap(
        match &action {
            ArgsAction::Open { keymap, .. } => *keymap,
            _ => None,
        },
        env_keymap.as_deref(),
        settings.keymap,
    ) {
        Ok(resolved) => resolved,
        Err(err) => {
            eprintln!("{}: {err}", env!("CARGO_PKG_NAME"));
            return ExitCode::FAILURE;
        }
    };
    // Same precedence for the theme.
    if let ArgsAction::Open {
        theme: Some(theme), ..
    } = action
    {
        settings.theme = theme;
    }

    let mut app = match App::open_many_with(&paths, settings) {
        Ok(app) => app,
        Err(err) => {
            eprintln!("{}: {err}", env!("CARGO_PKG_NAME"));
            return ExitCode::FAILURE;
        }
    };
    if let Some(session) = restoring {
        let missing = app.restore_session(session);
        // Said on the status line rather than on stderr: stderr is about to
        // be covered by the alternate screen, and a file that has moved since
        // the session was saved is worth knowing about without being worth
        // refusing to start over.
        if !missing.is_empty() {
            app.status_message = Some(format!("session: {} missing", missing.join(", ")));
        }
    }
    match run(&mut app) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{}: {err}", env!("CARGO_PKG_NAME"));
            ExitCode::FAILURE
        }
    }
}
