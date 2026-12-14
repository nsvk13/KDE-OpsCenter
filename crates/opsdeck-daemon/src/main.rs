use std::io::Write as _;
use std::process::ExitCode;

use opsdeck_daemon::{DaemonError, Mode};

const USAGE: &str = "\
Usage: opsdeck-daemon [--demo]

Serves infrastructure status on the session D-Bus.

Options:
  --demo         Serve synthetic demo data under the demo bus name
  -h, --help     Show this help
  -V, --version  Show the version

Environment:
  OPSDECK_LOG    Log level: error, warn, info (default), debug or trace

Exit status:
  0  stopped by SIGTERM or SIGINT
  1  failure, including the loss of the bus connection or name
  2  invalid command line
  3  no session bus, or another daemon owns the name
";

const EXIT_USAGE: u8 = 2;
const EXIT_UNAVAILABLE: u8 = 3;

fn main() -> ExitCode {
    let mut mode = Mode::Live;
    for argument in std::env::args_os().skip(1) {
        match argument.to_str() {
            Some("--demo") => mode = Mode::Demo,
            Some("-h" | "--help") => return print(USAGE),
            Some("-V" | "--version") => {
                return print(concat!("opsdeck-daemon ", env!("CARGO_PKG_VERSION"), "\n"));
            }
            _ => {
                let _ = writeln!(
                    std::io::stderr(),
                    "opsdeck-daemon: unexpected argument {argument:?}\n\n{USAGE}"
                );
                return ExitCode::from(EXIT_USAGE);
            }
        }
    }
    opsdeck_daemon::init_logging();
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            tracing::error!(%error, "cannot start the async runtime");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(opsdeck_daemon::run(mode)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error @ (DaemonError::AlreadyRunning(_) | DaemonError::SessionBus(_))) => {
            tracing::error!(%error);
            ExitCode::from(EXIT_UNAVAILABLE)
        }
        Err(error) => {
            tracing::error!(%error);
            ExitCode::FAILURE
        }
    }
}

fn print(text: &str) -> ExitCode {
    let mut out = std::io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => ExitCode::FAILURE,
        Err(error) => {
            let _ = writeln!(
                std::io::stderr(),
                "opsdeck-daemon: cannot write the output: {error}"
            );
            ExitCode::FAILURE
        }
    }
}
