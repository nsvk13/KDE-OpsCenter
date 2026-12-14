use std::ffi::OsString;

use opsdeck_core::ProviderId;

pub(crate) const USAGE: &str = "\
Usage: opsdeck [--demo] <command> [options]

Commands:
  status [--json]      Show the current status snapshot
  providers [--json]   List providers with their state
  refresh [<id>]       Ask the daemon to refresh one provider or all of them
  doctor               Diagnose the connection to the daemon
  demo                 Run a demo daemon with synthetic data in the foreground

Options:
  --demo               Talk to the demo daemon instead of the live one
  -h, --help           Show this help
  -V, --version        Show the version

Exit status:
  0  success
  1  other failure: bus error, timeout, error reply, unwritable output
  2  invalid command line
  3  no session bus, or no daemon owns the name (demo: one already runs)
  4  the daemon sent a document this version cannot read or re-encode
  5  the daemon rejected the request (invalid or unknown provider id)
";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Status { json: bool },
    Providers { json: bool },
    Refresh { provider: Option<ProviderId> },
    Doctor,
    Demo,
    Help,
    Version,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Invocation {
    pub(crate) demo: bool,
    pub(crate) command: Command,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ArgsError {
    #[error("missing command")]
    MissingCommand,
    #[error("unknown command '{0}'")]
    UnknownCommand(String),
    #[error("unexpected argument '{0}'")]
    UnexpectedArgument(String),
    #[error("arguments must be valid UTF-8")]
    NotUtf8,
    #[error("invalid provider id '{id}': {reason}")]
    InvalidProvider {
        id: String,
        reason: opsdeck_core::ProviderIdError,
    },
}

/// Parses everything after the program name.
pub(crate) fn parse(
    arguments: impl IntoIterator<Item = OsString>,
) -> Result<Invocation, ArgsError> {
    let arguments = arguments
        .into_iter()
        .map(|argument| argument.into_string().map_err(|_| ArgsError::NotUtf8))
        .collect::<Result<Vec<_>, _>>()?;
    let mut demo = false;
    let mut words = Vec::with_capacity(arguments.len());
    for argument in &arguments {
        match argument.as_str() {
            "--demo" => demo = true,
            "-h" | "--help" => {
                return Ok(Invocation {
                    demo,
                    command: Command::Help,
                });
            }
            "-V" | "--version" => {
                return Ok(Invocation {
                    demo,
                    command: Command::Version,
                });
            }
            _ => words.push(argument.as_str()),
        }
    }
    let (&name, rest) = words.split_first().ok_or(ArgsError::MissingCommand)?;
    let command = match name {
        "status" => Command::Status {
            json: json_flag(rest)?,
        },
        "providers" => Command::Providers {
            json: json_flag(rest)?,
        },
        "refresh" => Command::Refresh {
            provider: provider_argument(rest)?,
        },
        "doctor" => no_arguments(rest, Command::Doctor)?,
        "demo" => no_arguments(rest, Command::Demo)?,
        other => return Err(ArgsError::UnknownCommand(other.to_owned())),
    };
    Ok(Invocation { demo, command })
}

fn json_flag(rest: &[&str]) -> Result<bool, ArgsError> {
    match rest {
        [] => Ok(false),
        ["--json"] => Ok(true),
        ["--json", unexpected, ..] | [unexpected, ..] => {
            Err(ArgsError::UnexpectedArgument((*unexpected).to_owned()))
        }
    }
}

fn provider_argument(rest: &[&str]) -> Result<Option<ProviderId>, ArgsError> {
    match rest {
        [] => Ok(None),
        [id] => id
            .parse()
            .map(Some)
            .map_err(|reason| ArgsError::InvalidProvider {
                id: (*id).to_owned(),
                reason,
            }),
        [_, unexpected, ..] => Err(ArgsError::UnexpectedArgument((*unexpected).to_owned())),
    }
}

fn no_arguments(rest: &[&str], command: Command) -> Result<Command, ArgsError> {
    match rest.first() {
        None => Ok(command),
        Some(unexpected) => Err(ArgsError::UnexpectedArgument((*unexpected).to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_words(words: &[&str]) -> Result<Invocation, ArgsError> {
        parse(words.iter().map(OsString::from))
    }

    #[test]
    fn parses_commands_and_flags() {
        assert_eq!(
            parse_words(&["status"]),
            Ok(Invocation {
                demo: false,
                command: Command::Status { json: false }
            })
        );
        assert_eq!(
            parse_words(&["--demo", "providers", "--json"]),
            Ok(Invocation {
                demo: true,
                command: Command::Providers { json: true }
            })
        );
        assert_eq!(
            parse_words(&["refresh", "edge", "--demo"]),
            Ok(Invocation {
                demo: true,
                command: Command::Refresh {
                    provider: Some("edge".parse().expect("valid id"))
                }
            })
        );
        assert_eq!(
            parse_words(&["refresh"]).map(|invocation| invocation.command),
            Ok(Command::Refresh { provider: None })
        );
        assert_eq!(
            parse_words(&["doctor"]).map(|invocation| invocation.command),
            Ok(Command::Doctor)
        );
        assert_eq!(
            parse_words(&["demo"]).map(|invocation| invocation.command),
            Ok(Command::Demo)
        );
        assert_eq!(
            parse_words(&["status", "--help"]).map(|invocation| invocation.command),
            Ok(Command::Help)
        );
        assert_eq!(
            parse_words(&["-V"]).map(|invocation| invocation.command),
            Ok(Command::Version)
        );
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(parse_words(&[]), Err(ArgsError::MissingCommand));
        assert_eq!(parse_words(&["--demo"]), Err(ArgsError::MissingCommand));
        assert_eq!(
            parse_words(&["stats"]),
            Err(ArgsError::UnknownCommand("stats".to_owned()))
        );
        assert_eq!(
            parse_words(&["status", "-j"]),
            Err(ArgsError::UnexpectedArgument("-j".to_owned()))
        );
        assert_eq!(
            parse_words(&["status", "--json", "now"]),
            Err(ArgsError::UnexpectedArgument("now".to_owned()))
        );
        assert_eq!(
            parse_words(&["doctor", "now"]),
            Err(ArgsError::UnexpectedArgument("now".to_owned()))
        );
        assert_eq!(
            parse_words(&["refresh", "a", "b"]),
            Err(ArgsError::UnexpectedArgument("b".to_owned()))
        );
        assert!(matches!(
            parse_words(&["refresh", "-x"]),
            Err(ArgsError::InvalidProvider { .. })
        ));
        assert!(matches!(
            parse_words(&["refresh", "Edge Gateway"]),
            Err(ArgsError::InvalidProvider { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_non_utf8_arguments() {
        use std::os::unix::ffi::OsStringExt;
        let invalid = OsString::from_vec(vec![0xff, 0xfe]);
        assert_eq!(
            parse([OsString::from("refresh"), invalid]),
            Err(ArgsError::NotUtf8)
        );
    }
}
