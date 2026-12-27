//! The `rustev` binary: collects its arguments, runs one command and exits
//! with its status (spec 006, 3.2).

use std::io::Write;
use std::process::ExitCode;

use rustev_cli::{Context, execute};

fn main() -> ExitCode {
    let mut argv = Vec::new();
    for a in std::env::args_os().skip(1) {
        match a.into_string() {
            Ok(s) => argv.push(s),
            Err(_) => {
                eprintln!("rustev: arguments must be valid UTF-8");
                return ExitCode::from(rustev_cli::out::code::USAGE);
            }
        }
    }
    let exit = execute(
        &argv,
        &Context {
            handle_signals: true,
            ..Context::default()
        },
    );
    // A result that did not reach stdout is no success (3.1.2). Any other
    // status is already a failure and says more than `io_error` would.
    let mut stdout = std::io::stdout();
    let written = stdout.write_all(&exit.stdout).and_then(|()| stdout.flush());
    // A closed stderr cannot be reported anywhere else.
    let _ = std::io::stderr().write_all(exit.stderr.as_bytes());
    match written {
        Ok(()) => ExitCode::from(exit.code),
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "rustev: stdout: {e}");
            ExitCode::from(match exit.code {
                rustev_cli::out::code::OK => rustev_cli::out::code::IO,
                code => code,
            })
        }
    }
}
