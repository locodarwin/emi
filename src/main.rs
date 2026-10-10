use std::process::ExitCode;

/// What a command-line invocation asks for. Small on purpose: milestone 0 has
/// nothing but a version, usage, and a placeholder for the real path.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    Version,
    Usage,
    NotBuilt(String),
}

fn resolve_action(args: &[String]) -> Action {
    match args {
        [] => Action::Usage,
        [flag] if flag == "--version" || flag == "-V" => Action::Version,
        [path] => Action::NotBuilt(path.clone()),
        _ => Action::Usage,
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match resolve_action(&args) {
        Action::Version => {
            println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Action::Usage => {
            println!(
                "{} - read and write markdown in the terminal\n\n\
                 Usage: {} [file.md]\n\n\
                 Options:\n\
                   -V, --version  print the version",
                env!("CARGO_PKG_NAME"),
                env!("CARGO_PKG_NAME"),
            );
            ExitCode::SUCCESS
        }
        Action::NotBuilt(path) => {
            eprintln!(
                "{}: reading {} is not implemented yet (milestone 1)",
                env!("CARGO_PKG_NAME"),
                path
            );
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, resolve_action};

    #[test]
    fn version_flags_resolve_to_version() {
        assert_eq!(resolve_action(&["--version".into()]), Action::Version);
        assert_eq!(resolve_action(&["-V".into()]), Action::Version);
    }

    #[test]
    fn bare_invocation_is_usage() {
        assert_eq!(resolve_action(&[]), Action::Usage);
    }

    #[test]
    fn more_than_one_argument_is_usage() {
        assert_eq!(
            resolve_action(&["a.md".into(), "b.md".into()]),
            Action::Usage
        );
    }

    #[test]
    fn a_path_is_not_built_yet() {
        assert_eq!(
            resolve_action(&["notes.md".into()]),
            Action::NotBuilt("notes.md".into())
        );
    }
}
