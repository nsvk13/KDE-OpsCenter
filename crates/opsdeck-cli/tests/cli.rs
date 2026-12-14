//! End-to-end tests of the `opsdeck` binary against `opsdeck demo` on a
//! private bus.

#[path = "../../opsdeck-daemon/tests/support/bus.rs"]
mod bus;

use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use opsdeck_core::dbus::{BUS_NAME, DEMO_BUS_NAME, OBJECT_PATH};
use opsdeck_core::snapshot::{DaemonMode, MAX_PROVIDERS, SCHEMA_VERSION, Snapshot, is_unsafe_char};

use crate::bus::TestBus;

const PATIENCE: Duration = Duration::from_secs(10);

fn opsdeck(bus: &TestBus, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_opsdeck"))
        .args(arguments)
        .env_clear()
        .envs(bus.environment())
        .stdin(Stdio::null())
        .output()
        .expect("run opsdeck")
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).expect("UTF-8 output")
}

struct DemoDaemon(Child);

impl DemoDaemon {
    fn start(bus: &TestBus) -> Self {
        let child = Command::new(env!("CARGO_BIN_EXE_opsdeck"))
            .arg("demo")
            .env_clear()
            .envs(bus.environment())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start opsdeck demo");
        let demo = Self(child);
        let deadline = Instant::now() + PATIENCE;
        while !opsdeck(bus, &["--demo", "status"]).status.success() {
            assert!(Instant::now() < deadline, "demo daemon did not come up");
            std::thread::sleep(Duration::from_millis(50));
        }
        demo
    }

    fn terminate(mut self) -> std::process::ExitStatus {
        let status = Command::new("kill")
            .args(["-TERM", &self.0.id().to_string()])
            .status()
            .expect("run kill");
        assert!(status.success());
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(status) = self.0.try_wait().expect("poll demo daemon") {
                return status;
            }
            assert!(Instant::now() < deadline, "demo daemon did not stop");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for DemoDaemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn reports_a_missing_daemon_with_exit_code_3() {
    let bus = TestBus::start();
    for arguments in [
        &["status"][..],
        &["providers", "--json"],
        &["refresh"],
        &["doctor"],
    ] {
        let output = opsdeck(&bus, arguments);
        assert_eq!(output.status.code(), Some(3), "{arguments:?}");
        let report = if arguments == ["doctor"] {
            &output.stdout
        } else {
            &output.stderr
        };
        assert!(text(report).contains("no daemon owns"), "{arguments:?}");
    }
}

#[test]
fn rejects_usage_errors_with_exit_code_2() {
    let bus = TestBus::start();
    for arguments in [
        &[][..],
        &["bogus"],
        &["status", "--yaml"],
        &["refresh", "-x"],
        &["refresh", "a", "b"],
    ] {
        let output = opsdeck(&bus, arguments);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert!(text(&output.stderr).contains("Usage:"), "{arguments:?}");
    }
    let help = opsdeck(&bus, &["--help"]);
    assert!(help.status.success());
    assert!(text(&help.stdout).starts_with("Usage: opsdeck"));
}

#[test]
fn reports_an_unreachable_session_bus_with_exit_code_3() {
    let bus = TestBus::start();
    let output = Command::new(env!("CARGO_BIN_EXE_opsdeck"))
        .arg("status")
        .env_clear()
        .env("HOME", bus.home())
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/opsdeck-test-bus",
        )
        .output()
        .expect("run opsdeck");
    assert_eq!(output.status.code(), Some(3));
    assert!(text(&output.stderr).contains("cannot connect to the session bus"));

    let demo = Command::new(env!("CARGO_BIN_EXE_opsdeck"))
        .arg("demo")
        .env_clear()
        .env("HOME", bus.home())
        .env("OPSDECK_LOG", "info")
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/opsdeck-test-bus",
        )
        .output()
        .expect("run opsdeck demo");
    assert_eq!(demo.status.code(), Some(3));
    assert!(text(&demo.stderr).contains("cannot connect to the session bus"));
    assert!(!text(&demo.stderr).contains("serving"));
}

#[test]
fn gives_up_on_a_session_bus_that_never_answers() {
    let bus = TestBus::start();
    bus.pause();
    let output = output_within(
        Command::new(env!("CARGO_BIN_EXE_opsdeck"))
            .arg("status")
            .env_clear()
            .envs(bus.environment())
            .stdout(Stdio::piped()),
        PATIENCE,
    );
    bus.resume();
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains("session bus did not answer"));
}

#[test]
fn reports_output_errors_other_than_a_closed_pipe() {
    let bus = TestBus::start();
    let full = std::fs::File::create("/dev/full").expect("open /dev/full");
    let output = output_within(
        Command::new(env!("CARGO_BIN_EXE_opsdeck"))
            .arg("--help")
            .env_clear()
            .envs(bus.environment())
            .stdout(full),
        PATIENCE,
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(
        text(&output.stderr).contains("cannot write the output"),
        "{output:?}"
    );
}

#[test]
fn ends_quietly_when_the_reader_closes_the_pipe() {
    let bus = TestBus::start();
    for arguments in [&["--help"][..], &["--version"]] {
        let output = with_closed_stdout(bus.environment(), arguments);
        assert_eq!(output.status.code(), Some(1), "{arguments:?}: {output:?}");
        assert!(output.stderr.is_empty(), "{arguments:?}: {output:?}");
    }
}

fn with_closed_stdout(environment: Vec<(&'static str, String)>, arguments: &[&str]) -> Output {
    let (reader, writer) = std::io::pipe().expect("create a pipe");
    drop(reader);
    output_within(
        Command::new(env!("CARGO_BIN_EXE_opsdeck"))
            .args(arguments)
            .env_clear()
            .envs(environment)
            .stdout(writer),
        PATIENCE,
    )
}

/// Runs `command` to completion, failing the test instead of hanging when it
/// takes longer than `limit`. The caller chooses where stdout goes.
fn output_within(command: &mut Command, limit: Duration) -> Output {
    let child = command
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run opsdeck");
    let pid = child.id().to_string();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || sender.send(child.wait_with_output()));
    match receiver.recv_timeout(limit) {
        Ok(output) => output.expect("collect opsdeck output"),
        Err(_) => {
            let _ = Command::new("kill").args(["-KILL", &pid]).status();
            panic!("opsdeck still ran after {limit:?}");
        }
    }
}

/// What the impostor below answers to `GetSnapshot`.
enum Reply {
    Document(String),
    Refusal(String),
    StandardRefusal(String),
    Silence,
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.example.Impostor")]
enum ImpostorError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Refused(String),
}

/// A program that took the daemon's bus name.
struct Impostor(Reply);

#[zbus::interface(name = "io.github.opsdeck.OpsDeck1.Status")]
impl Impostor {
    async fn get_snapshot(&self) -> Result<String, ImpostorError> {
        match &self.0 {
            Reply::Document(document) => Ok(document.clone()),
            Reply::Refusal(description) => Err(ImpostorError::Refused(description.clone())),
            Reply::StandardRefusal(description) => Err(ImpostorError::ZBus(
                zbus::fdo::Error::Failed(description.clone()).into(),
            )),
            Reply::Silence => std::future::pending().await,
        }
    }
}

async fn impostor(bus: &TestBus, reply: Reply) -> zbus::Connection {
    zbus::connection::Builder::address(bus.address())
        .serve_at(OBJECT_PATH, Impostor(reply))
        .name(BUS_NAME)
        .build()
        .await
        .expect("serve the impostor")
}

async fn opsdeck_beside(bus: &TestBus, arguments: &'static [&'static str]) -> Output {
    let environment = bus.environment();
    tokio::task::spawn_blocking(move || {
        output_within(
            Command::new(env!("CARGO_BIN_EXE_opsdeck"))
                .args(arguments)
                .env_clear()
                .envs(environment)
                .stdout(Stdio::piped()),
            PATIENCE,
        )
    })
    .await
    .expect("join opsdeck")
}

fn assert_terminal_safe(output: &Output, arguments: &[&str]) {
    for stream in [&output.stdout, &output.stderr] {
        let unsafe_characters: Vec<char> = text(stream)
            .chars()
            .filter(|&character| character != '\n' && is_unsafe_char(character))
            .collect();
        assert!(
            unsafe_characters.is_empty(),
            "{arguments:?} printed {unsafe_characters:?}"
        );
    }
}

/// A valid version 1 document whose free text carries terminal control
/// sequences. JSON allows C1 controls, DEL, bidi controls and separators raw
/// in strings, so they are inserted raw; C0 controls must be escaped.
/// `padding` adds an unknown field of that many bytes.
fn hostile_document(providers: usize, padding: usize) -> String {
    let provider = |index: usize| {
        format!(
            r#"{{"id": "host-{index}", "kind": "kubernetes", "name": "Edge\u001b]0;owned\u0007 {csi}2J",
                "status": "ok", "freshness": "fresh", "attention": "critical",
                "kubernetes": {{"context": "prod{rlo}{alm}{ls}{del}", "production": true}}}}"#,
            csi = '\u{9b}',
            rlo = '\u{202e}',
            alm = '\u{61c}',
            ls = '\u{2028}',
            del = '\u{7f}',
        )
    };
    let providers: Vec<String> = (0..providers).map(provider).collect();
    format!(
        r#"{{"schema_version": 1, "x\u001b[2J{csi}": "{csi}31m", "padding": "{padding}",
            "daemon": {{"version": "1\u001b[31m", "mode": "live", "instance_id": "a{rlo}b", "started_at": 1}},
            "generation": 1, "generated_at": 1, "attention": "critical",
            "providers": [{providers}]}}"#,
        csi = '\u{9b}',
        rlo = '\u{202e}',
        padding = "x".repeat(padding),
        providers = providers.join(","),
    )
}

#[tokio::test]
async fn keeps_control_sequences_from_an_impostor_off_the_terminal() {
    let bus = TestBus::start();
    let document = hostile_document(1, 0);
    let _impostor = impostor(&bus, Reply::Document(document.clone())).await;
    let published: serde_json::Value = serde_json::from_str(&document).expect("valid document");

    for arguments in [
        &["status"][..],
        &["providers"],
        &["doctor"],
        &["status", "--json"],
        &["providers", "--json"],
    ] {
        let output = opsdeck_beside(&bus, arguments).await;
        assert_eq!(output.status.code(), Some(0), "{arguments:?}: {output:?}");
        assert_terminal_safe(&output, arguments);
    }
    let status = opsdeck_beside(&bus, &["status", "--json"]).await;
    let printed: serde_json::Value = serde_json::from_slice(&status.stdout).expect("JSON");
    assert_eq!(printed, published, "escaping keeps the document's value");
    let providers = opsdeck_beside(&bus, &["providers", "--json"]).await;
    let printed: serde_json::Value = serde_json::from_slice(&providers.stdout).expect("JSON");
    assert_eq!(printed, published["providers"]);

    let environment = bus.environment();
    let closed =
        tokio::task::spawn_blocking(move || with_closed_stdout(environment, &["status", "--json"]))
            .await
            .expect("join opsdeck");
    assert_eq!(closed.status.code(), Some(1), "{closed:?}");
    assert!(closed.stderr.is_empty(), "{closed:?}");
}

#[tokio::test]
async fn sanitizes_error_replies_from_an_impostor() {
    let hostile = "no \u{1b}[2J\u{9b}31m\u{202e}way";
    for (reply, name) in [
        (
            Reply::Refusal(hostile.to_owned()),
            "org.example.Impostor.Refused",
        ),
        (
            Reply::StandardRefusal(hostile.to_owned()),
            "org.freedesktop.DBus.Error.Failed",
        ),
    ] {
        let bus = TestBus::start();
        let _impostor = impostor(&bus, reply).await;
        let output = opsdeck_beside(&bus, &["status"]).await;
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(text(&output.stderr).contains(name), "{output:?}");
        assert!(text(&output.stderr).contains('\u{FFFD}'), "{output:?}");
        assert_terminal_safe(&output, &["status"]);
    }
}

#[tokio::test]
async fn rejects_documents_it_cannot_read_with_exit_code_4() {
    for document in [
        r#"{"schema_version": 2, "providers": "reshaped"}"#.to_owned(),
        "{".to_owned(),
        hostile_document(1, 70_000),
        hostile_document(MAX_PROVIDERS + 1, 0),
    ] {
        let bus = TestBus::start();
        let _impostor = impostor(&bus, Reply::Document(document)).await;
        let output = opsdeck_beside(&bus, &["status", "--json"]).await;
        assert_eq!(output.status.code(), Some(4), "{output:?}");
        assert!(output.stdout.is_empty());
        assert_terminal_safe(&output, &["status", "--json"]);
    }
}

#[tokio::test]
async fn gives_up_on_a_daemon_that_never_answers() {
    let bus = TestBus::start();
    let _impostor = impostor(&bus, Reply::Silence).await;
    let started = Instant::now();
    let output = opsdeck_beside(&bus, &["status"]).await;
    assert!(started.elapsed() < PATIENCE, "took {:?}", started.elapsed());
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains("daemon did not answer"));
}

#[tokio::test]
async fn talks_to_the_demo_daemon_end_to_end() {
    let bus = TestBus::start();
    let demo = DemoDaemon::start(&bus);

    let status = opsdeck(&bus, &["--demo", "status", "--json"]);
    assert!(status.status.success());
    let snapshot = Snapshot::from_json(text(&status.stdout).trim_end())
        .expect("status --json prints a snapshot");
    assert_eq!(snapshot.schema_version, SCHEMA_VERSION);
    assert_eq!(snapshot.daemon.mode, DaemonMode::Demo);
    assert_eq!(snapshot.providers.len(), 5);

    let human = opsdeck(&bus, &["--demo", "status"]);
    assert!(human.status.success());
    assert!(text(&human.stdout).starts_with("OpsDeck daemon"));
    assert!(text(&human.stdout).contains("Edge gateway"));

    let providers = opsdeck(&bus, &["--demo", "providers", "--json"]);
    let providers: serde_json::Value =
        serde_json::from_slice(&providers.stdout).expect("providers --json is JSON");
    assert_eq!(providers.as_array().map(Vec::len), Some(5));

    assert!(opsdeck(&bus, &["--demo", "refresh"]).status.success());
    assert!(
        opsdeck(&bus, &["--demo", "refresh", "edge"])
            .status
            .success()
    );
    let rejected = opsdeck(&bus, &["--demo", "refresh", "nope"]);
    assert_eq!(rejected.status.code(), Some(5));
    assert!(text(&rejected.stderr).contains("no provider has the id 'nope'"));

    let doctor = opsdeck(&bus, &["--demo", "doctor"]);
    assert!(doctor.status.success());
    assert!(text(&doctor.stdout).contains("demo daemon: running"));
    assert!(text(&doctor.stdout).contains("live daemon: not running"));

    let live = opsdeck(&bus, &["status"]);
    assert_eq!(
        live.status.code(),
        Some(3),
        "the demo daemon never answers for the live name"
    );

    let duplicate = opsdeck(&bus, &["demo"]);
    assert_eq!(
        duplicate.status.code(),
        Some(3),
        "a second demo daemon refuses to start"
    );

    assert!(
        demo.terminate().success(),
        "demo daemon exits cleanly on SIGTERM"
    );
    let connection = bus.connect().await;
    let dbus = zbus::fdo::DBusProxy::new(&connection)
        .await
        .expect("bus proxy");
    let name = zbus::names::BusName::try_from(DEMO_BUS_NAME).expect("valid name");
    assert!(
        !dbus.name_has_owner(name).await.expect("NameHasOwner"),
        "name released"
    );
}
