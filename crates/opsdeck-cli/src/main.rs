mod args;
mod client;
mod output;

use std::fmt;
use std::io::{self, Write as _};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use opsdeck_core::dbus;
use opsdeck_core::snapshot::{Attention, ProviderState, sanitize_str};
use opsdeck_daemon::{DaemonError, Mode};

use crate::args::{Command, Invocation, USAGE};
use crate::client::{Client, ClientError};

const EXIT_FAILURE: u8 = 1;
const EXIT_USAGE: u8 = 2;
const EXIT_UNAVAILABLE: u8 = 3;
const EXIT_PROTOCOL: u8 = 4;
const EXIT_REJECTED: u8 = 5;

#[derive(Debug, thiserror::Error)]
enum Failure {
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error("cannot write the output: {0}")]
    Output(#[from] io::Error),
}

fn main() -> ExitCode {
    let invocation = match args::parse(std::env::args_os().skip(1)) {
        Ok(invocation) => invocation,
        Err(error) => {
            complain(format_args!("{error}\n\n{USAGE}"));
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let result = match invocation.command {
        Command::Help => print(USAGE),
        Command::Version => print(concat!("opsdeck ", env!("CARGO_PKG_VERSION"), "\n")),
        _ => match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime.block_on(execute(invocation)),
            Err(error) => {
                complain(format_args!("cannot start the async runtime: {error}"));
                return ExitCode::from(EXIT_FAILURE);
            }
        },
    };
    match result {
        Ok(code) => code,
        // The reader closed the pipe before reading everything; nothing to report.
        Err(Failure::Output(error)) if error.kind() == io::ErrorKind::BrokenPipe => {
            ExitCode::from(EXIT_FAILURE)
        }
        Err(failure) => {
            complain(format_args!("{failure}"));
            match failure {
                Failure::Client(error) => exit_code(&error),
                Failure::Output(_) => ExitCode::from(EXIT_FAILURE),
            }
        }
    }
}

async fn execute(invocation: Invocation) -> Result<ExitCode, Failure> {
    let Invocation { demo, command } = invocation;
    if command == Command::Demo {
        return Ok(run_demo().await);
    }
    let client = Client::connect(demo).await?;
    match command {
        Command::Status { json } => status(&client, json).await,
        Command::Providers { json } => providers(&client, json).await,
        Command::Refresh { provider } => {
            client.refresh(provider.as_ref()).await?;
            print("Refresh requested.\n")
        }
        Command::Doctor => doctor(&client).await,
        Command::Demo | Command::Help | Command::Version => Ok(ExitCode::SUCCESS),
    }
}

async fn status(client: &Client, json: bool) -> Result<ExitCode, Failure> {
    let fetched = client.fetch().await?;
    if json {
        print_json(&fetched.document()?)
    } else {
        print(&output::render_status(&fetched.snapshot, unix_now()))
    }
}

async fn providers(client: &Client, json: bool) -> Result<ExitCode, Failure> {
    let fetched = client.fetch().await?;
    if json {
        let document = fetched.document()?;
        print_json(
            document
                .get("providers")
                .unwrap_or(&serde_json::Value::Null),
        )
    } else {
        print(&output::render_providers(&fetched.snapshot, unix_now()))
    }
}

async fn doctor(client: &Client) -> Result<ExitCode, Failure> {
    let mut out = io::stdout();
    writeln!(out, "session bus: connected")?;
    for (label, name) in [
        ("live daemon", dbus::BUS_NAME),
        ("demo daemon", dbus::DEMO_BUS_NAME),
    ] {
        match client.owner_of(name).await? {
            Some(owner) => writeln!(out, "{label}: running as {owner} ({name})")?,
            None => writeln!(out, "{label}: not running ({name})")?,
        }
    }
    let fetched = match client.fetch().await {
        Ok(fetched) => fetched,
        Err(error) => {
            writeln!(out, "selected daemon ({}): {error}", client.bus_name())?;
            return Ok(exit_code(&error));
        }
    };
    let snapshot = &fetched.snapshot;
    writeln!(
        out,
        "selected daemon: version {}, instance {}, generation {}, schema {}",
        sanitize_str(&snapshot.daemon.version),
        sanitize_str(&snapshot.daemon.instance_id),
        snapshot.generation,
        snapshot.schema_version,
    )?;
    let troubled: Vec<&str> = snapshot
        .providers
        .iter()
        .filter(|provider| {
            matches!(
                provider.status,
                ProviderState::Failed | ProviderState::Unavailable
            ) || provider.attention == Attention::Critical
        })
        .map(|provider| provider.id.as_str())
        .collect();
    writeln!(
        out,
        "providers: {} total, failing or critical: {}",
        snapshot.providers.len(),
        if troubled.is_empty() {
            "none".to_owned()
        } else {
            troubled.join(", ")
        },
    )?;
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

async fn run_demo() -> ExitCode {
    opsdeck_daemon::init_logging();
    match opsdeck_daemon::run(Mode::Demo).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            complain(format_args!("{error}"));
            ExitCode::from(match error {
                DaemonError::AlreadyRunning(_) | DaemonError::SessionBus(_) => EXIT_UNAVAILABLE,
                _ => EXIT_FAILURE,
            })
        }
    }
}

fn print(text: &str) -> Result<ExitCode, Failure> {
    let mut out = io::stdout().lock();
    out.write_all(text.as_bytes())?;
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

fn print_json(value: &serde_json::Value) -> Result<ExitCode, Failure> {
    let mut out = io::stdout().lock();
    output::write_json(&mut out, value)?;
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

fn complain(message: fmt::Arguments<'_>) {
    // There is nowhere left to report a failure to write to stderr.
    let _ = writeln!(io::stderr(), "opsdeck: {message}");
}

fn exit_code(error: &ClientError) -> ExitCode {
    ExitCode::from(match error {
        ClientError::NoSessionBus(_) | ClientError::NotRunning(_) => EXIT_UNAVAILABLE,
        ClientError::BadSnapshot(_) | ClientError::Reencode(_) => EXIT_PROTOCOL,
        ClientError::Rejected(_) => EXIT_REJECTED,
        ClientError::Timeout
        | ClientError::BusTimeout
        | ClientError::Remote { .. }
        | ClientError::Bus(_) => EXIT_FAILURE,
    })
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}
