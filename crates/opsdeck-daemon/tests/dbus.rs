//! End-to-end tests of the daemon binary on a private bus.

#[path = "support/bus.rs"]
mod bus;

use std::os::unix::net::UnixListener;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use futures_util::StreamExt as _;
use opsdeck_core::dbus::{API_REVISION, BUS_NAME, DEMO_BUS_NAME, ERROR_PREFIX};
use opsdeck_core::snapshot::{DaemonMode, Snapshot};
use tokio::process::{Child, Command};
use tokio::time::timeout;
use zbus::fdo::DBusProxy;
use zbus::names::BusName;
use zbus::proxy::CacheProperties;

use crate::bus::TestBus;

const STEP: Duration = Duration::from_millis(50);
const PATIENCE: Duration = Duration::from_secs(10);

#[zbus::proxy(
    interface = "io.github.opsdeck.OpsDeck1.Status",
    default_path = "/io/github/opsdeck/OpsDeck1"
)]
trait Status {
    #[zbus(property)]
    fn version(&self) -> zbus::Result<u32>;
    fn get_snapshot(&self) -> zbus::Result<String>;
    fn refresh_all(&self) -> zbus::Result<()>;
    fn refresh(&self, id: &str) -> zbus::Result<()>;
    #[zbus(signal)]
    fn snapshot_changed(&self, snapshot: &str) -> zbus::Result<()>;
}

fn spawn_daemon(bus: &TestBus, demo: bool) -> Child {
    daemon_command(bus, demo)
        .spawn()
        .expect("spawn opsdeck-daemon")
}

fn daemon_command(bus: &TestBus, demo: bool) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_opsdeck-daemon"));
    if demo {
        command.arg("--demo");
    }
    command
        .env_clear()
        .envs(bus.environment())
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

async fn stderr_of(daemon: Child) -> String {
    let output = timeout(PATIENCE, daemon.wait_with_output())
        .await
        .expect("daemon exits in time")
        .expect("collect daemon output");
    String::from_utf8(output.stderr).expect("UTF-8 log")
}

async fn owner(dbus: &DBusProxy<'_>, name: &'static str) -> Option<String> {
    let name = BusName::try_from(name).expect("valid bus name");
    match dbus.get_name_owner(name).await {
        Ok(owner) => Some(owner.to_string()),
        Err(zbus::fdo::Error::NameHasNoOwner(_)) => None,
        Err(error) => panic!("GetNameOwner failed: {error}"),
    }
}

async fn wait_for_owner(dbus: &DBusProxy<'_>, name: &'static str, present: bool) -> Option<String> {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let current = owner(dbus, name).await;
        if current.is_some() == present {
            return current;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{name} owner presence never became {present}"
        );
        tokio::time::sleep(STEP).await;
    }
}

async fn status_proxy<'a>(connection: &zbus::Connection, name: &'static str) -> StatusProxy<'a> {
    StatusProxy::builder(connection)
        .destination(name)
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .expect("status proxy")
}

async fn snapshot(status: &StatusProxy<'_>) -> Snapshot {
    Snapshot::from_json(&status.get_snapshot().await.expect("GetSnapshot")).expect("valid snapshot")
}

async fn wait_for_exit(daemon: &mut Child) -> ExitStatus {
    timeout(PATIENCE, daemon.wait())
        .await
        .expect("daemon exits in time")
        .expect("wait for daemon")
}

fn send_sigterm(daemon: &Child) {
    let pid = daemon.id().expect("daemon still running");
    let status = std::process::Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .expect("run kill");
    assert!(status.success());
}

fn error_name(error: &zbus::Error) -> String {
    use zbus::DBusError as _;
    match error {
        zbus::Error::MethodError(name, _, _) => name.to_string(),
        zbus::Error::FDO(error) => error.name().to_string(),
        other => panic!("expected a D-Bus error reply, got {other:?}"),
    }
}

#[tokio::test]
async fn serves_the_snapshot_and_announces_every_change_with_its_value() {
    let bus = TestBus::start();
    let _daemon = spawn_daemon(&bus, true);
    let connection = bus.connect().await;
    let dbus = DBusProxy::new(&connection).await.expect("bus proxy");
    wait_for_owner(&dbus, DEMO_BUS_NAME, true).await;

    let status = status_proxy(&connection, DEMO_BUS_NAME).await;
    assert_eq!(status.version().await.expect("Version"), API_REVISION);
    let mut changes = status.receive_snapshot_changed().await.expect("subscribe");
    let first = snapshot(&status).await;
    assert_eq!(first.daemon.mode, DaemonMode::Demo);
    let ids: Vec<&str> = first
        .providers
        .iter()
        .map(|provider| provider.id.as_str())
        .collect();
    assert_eq!(ids, ["kubernetes", "vpn", "build-01", "nas", "edge"]);

    // A signal sent between subscribing and fetching may carry a generation
    // the client has already seen; clients skip those.
    let mut generation = first.generation;
    let mut newer = 0;
    while newer < 3 {
        let changed = next_change(&mut changes).await;
        assert_eq!(changed.daemon.instance_id, first.daemon.instance_id);
        if changed.generation > generation {
            generation = changed.generation;
            newer += 1;
        }
    }
}

async fn next_change(changes: &mut SnapshotChangedStream) -> Snapshot {
    let signal = timeout(PATIENCE, changes.next())
        .await
        .expect("a change within the patience window")
        .expect("signal stream open");
    let args = signal.args().expect("SnapshotChanged arguments");
    Snapshot::from_json(args.snapshot()).expect("valid snapshot in signal")
}

#[tokio::test]
async fn validates_refresh_requests() {
    let bus = TestBus::start();
    let _daemon = spawn_daemon(&bus, true);
    let connection = bus.connect().await;
    wait_for_owner(
        &DBusProxy::new(&connection).await.expect("bus proxy"),
        DEMO_BUS_NAME,
        true,
    )
    .await;
    let status = status_proxy(&connection, DEMO_BUS_NAME).await;

    status.refresh_all().await.expect("RefreshAll");
    status
        .refresh("edge")
        .await
        .expect("Refresh of a known provider");
    let unknown = status.refresh("nope").await.expect_err("unknown provider");
    assert_eq!(
        error_name(&unknown),
        format!("{ERROR_PREFIX}.UnknownProvider")
    );
    for invalid in ["", "--help", "Edge", "a b", "a/b", &"x".repeat(65)] {
        let error = status
            .refresh(invalid)
            .await
            .expect_err("invalid provider id");
        assert_eq!(
            error_name(&error),
            format!("{ERROR_PREFIX}.InvalidProviderId"),
            "{invalid:?}"
        );
    }
}

#[tokio::test]
async fn a_second_instance_fails_without_taking_the_name() {
    let bus = TestBus::start();
    let _first = spawn_daemon(&bus, true);
    let connection = bus.connect().await;
    let dbus = DBusProxy::new(&connection).await.expect("bus proxy");
    let original = wait_for_owner(&dbus, DEMO_BUS_NAME, true).await;

    let mut second = spawn_daemon(&bus, true);
    let status = wait_for_exit(&mut second).await;
    assert_eq!(
        status.code(),
        Some(3),
        "exit code for an already running daemon"
    );
    assert_eq!(
        owner(&dbus, DEMO_BUS_NAME).await,
        original,
        "the first instance keeps the name"
    );
}

#[tokio::test]
async fn demo_and_live_instances_are_isolated() {
    let bus = TestBus::start();
    let _demo = spawn_daemon(&bus, true);
    let _live = spawn_daemon(&bus, false);
    let connection = bus.connect().await;
    let dbus = DBusProxy::new(&connection).await.expect("bus proxy");
    let demo_owner = wait_for_owner(&dbus, DEMO_BUS_NAME, true).await;
    let live_owner = wait_for_owner(&dbus, BUS_NAME, true).await;
    assert_ne!(demo_owner, live_owner);

    let live = snapshot(&status_proxy(&connection, BUS_NAME).await).await;
    assert_eq!(live.daemon.mode, DaemonMode::Live);
    assert!(
        live.providers.is_empty(),
        "live mode has no providers until configured"
    );
    let demo = snapshot(&status_proxy(&connection, DEMO_BUS_NAME).await).await;
    assert_eq!(demo.daemon.mode, DaemonMode::Demo);
    assert_ne!(demo.daemon.instance_id, live.daemon.instance_id);
}

#[tokio::test]
async fn shutdown_does_not_wait_forever_for_a_frozen_bus() {
    let bus = TestBus::start();
    let mut command = daemon_command(&bus, true);
    let daemon = command
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn opsdeck-daemon");
    let connection = bus.connect().await;
    let dbus = DBusProxy::new(&connection).await.expect("bus proxy");
    wait_for_owner(&dbus, DEMO_BUS_NAME, true).await;

    bus.pause();
    let started = std::time::Instant::now();
    send_sigterm(&daemon);
    let output = timeout(Duration::from_secs(8), daemon.wait_with_output())
        .await
        .expect("stops within the shutdown grace periods")
        .expect("collect daemon output");
    let elapsed = started.elapsed();
    bus.resume();
    assert!(output.status.success(), "{:?}", output.status);
    assert!(elapsed >= Duration::from_secs(3), "{elapsed:?}");
    let log = String::from_utf8(output.stderr).expect("UTF-8 log");
    assert!(log.contains("did not release the name"), "{log}");
}

#[tokio::test]
async fn exits_with_code_3_without_a_session_bus() {
    let bus = TestBus::start();
    let mut command = daemon_command(&bus, true);
    command
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/opsdeck-test-bus",
        )
        .stderr(Stdio::piped());
    let output = timeout(PATIENCE, command.output())
        .await
        .expect("gives up on the missing bus")
        .expect("run opsdeck-daemon");
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    let log = String::from_utf8(output.stderr).expect("UTF-8 log");
    assert!(log.contains("cannot connect to the session bus"), "{log}");
}

#[tokio::test]
async fn reports_output_errors_except_a_closed_pipe() {
    let (reader, closed) = std::io::pipe().expect("create a pipe");
    drop(reader);
    let full = std::fs::File::create("/dev/full").expect("open /dev/full");
    for (stdout, quiet) in [(Stdio::from(closed), true), (Stdio::from(full), false)] {
        // Command::output would replace the configured stdout with a pipe.
        let daemon = Command::new(env!("CARGO_BIN_EXE_opsdeck-daemon"))
            .arg("--version")
            .env_clear()
            .stdout(stdout)
            .stderr(Stdio::piped())
            .spawn()
            .expect("run opsdeck-daemon");
        let output = timeout(PATIENCE, daemon.wait_with_output())
            .await
            .expect("prints its version promptly")
            .expect("collect daemon output");
        let stderr = String::from_utf8(output.stderr).expect("UTF-8 log");
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert_eq!(stderr.is_empty(), quiet, "{stderr}");
        if !quiet {
            assert!(stderr.contains("cannot write the output"), "{stderr}");
        }
    }
}

#[tokio::test]
async fn sigterm_stops_promptly_and_releases_the_name() {
    let bus = TestBus::start();
    let mut daemon = spawn_daemon(&bus, true);
    let connection = bus.connect().await;
    let dbus = DBusProxy::new(&connection).await.expect("bus proxy");
    wait_for_owner(&dbus, DEMO_BUS_NAME, true).await;

    send_sigterm(&daemon);
    let status = timeout(Duration::from_secs(2), daemon.wait())
        .await
        .expect("stops well within the shutdown grace period")
        .expect("wait for daemon");
    assert!(status.success(), "clean exit after SIGTERM: {status:?}");
    assert_eq!(owner(&dbus, DEMO_BUS_NAME).await, None);
}

#[tokio::test]
async fn exits_with_a_failure_when_the_bus_goes_away() {
    let bus = TestBus::start();
    let mut command = daemon_command(&bus, true);
    let mut daemon = command
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn opsdeck-daemon");
    let connection = bus.connect().await;
    let dbus = DBusProxy::new(&connection).await.expect("bus proxy");
    wait_for_owner(&dbus, DEMO_BUS_NAME, true).await;

    drop(bus);
    let status = wait_for_exit(&mut daemon).await;
    assert_eq!(status.code(), Some(1), "{status:?}");
    let log = stderr_of(daemon).await;
    assert!(log.contains("connection was closed"), "{log}");
    assert!(!log.contains("lost ownership"), "{log}");
}

#[tokio::test]
async fn a_signal_during_startup_ends_the_daemon_cleanly() {
    let bus = TestBus::start();
    let socket = bus.home().join("silent.sock");
    let listener = UnixListener::bind(&socket).expect("bind a bus that never answers");
    listener
        .set_nonblocking(true)
        .expect("non-blocking listener");
    let mut command = daemon_command(&bus, true);
    let daemon = command
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}", socket.display()),
        )
        .env("OPSDECK_LOG", "info")
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn opsdeck-daemon");

    let _stuck = timeout(PATIENCE, async {
        loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    tokio::time::sleep(STEP).await;
                }
                Err(error) => panic!("accept: {error}"),
            }
        }
    })
    .await
    .expect("the daemon connects");

    send_sigterm(&daemon);
    let log = stderr_of(daemon).await;
    assert!(log.contains("SIGTERM during startup"), "{log}");
}

#[tokio::test]
async fn clients_recover_the_current_state_after_a_daemon_crash() {
    let bus = TestBus::start();
    let mut daemon = spawn_daemon(&bus, true);
    let connection = bus.connect().await;
    let dbus = DBusProxy::new(&connection).await.expect("bus proxy");
    let first_owner = wait_for_owner(&dbus, DEMO_BUS_NAME, true).await;
    let status = status_proxy(&connection, DEMO_BUS_NAME).await;
    let mut changes = status.receive_snapshot_changed().await.expect("subscribe");
    let before = snapshot(&status).await;

    daemon.start_kill().expect("kill daemon");
    wait_for_exit(&mut daemon).await;
    wait_for_owner(&dbus, DEMO_BUS_NAME, false).await;
    let gone = status
        .get_snapshot()
        .await
        .expect_err("no daemon to answer");
    assert!(
        matches!(
            error_name(&gone).as_str(),
            "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner"
        ),
        "{gone:?}"
    );

    let _restarted = spawn_daemon(&bus, true);
    let second_owner = wait_for_owner(&dbus, DEMO_BUS_NAME, true).await;
    assert_ne!(first_owner, second_owner);
    let after = snapshot(&status).await;
    assert_ne!(
        after.daemon.instance_id, before.daemon.instance_id,
        "clients can detect the restart"
    );
    loop {
        let changed = next_change(&mut changes).await;
        if changed.daemon.instance_id == after.daemon.instance_id {
            break;
        }
    }
}

fn open_file_descriptors(pid: u32) -> usize {
    std::fs::read_dir(format!("/proc/{pid}/fd"))
        .expect("read /proc fd list")
        .count()
}

fn resident_kib(pid: u32) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).expect("read /proc status");
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|value| value.trim().trim_end_matches("kB").trim().parse().ok())
        .expect("VmRSS in /proc status")
}

#[tokio::test]
async fn resources_stay_bounded_under_repeated_requests_and_reconnects() {
    let bus = TestBus::start();
    let daemon = spawn_daemon(&bus, true);
    let pid = daemon.id().expect("daemon pid");
    let connection = bus.connect().await;
    wait_for_owner(
        &DBusProxy::new(&connection).await.expect("bus proxy"),
        DEMO_BUS_NAME,
        true,
    )
    .await;
    let status = status_proxy(&connection, DEMO_BUS_NAME).await;

    let round = |count: usize| {
        let status = &status;
        let bus = &bus;
        async move {
            for index in 0..count {
                status.refresh_all().await.expect("RefreshAll");
                snapshot(status).await;
                if index % 25 == 0 {
                    let client = bus.connect().await;
                    let watcher = status_proxy(&client, DEMO_BUS_NAME).await;
                    let _subscription =
                        watcher.receive_snapshot_changed().await.expect("subscribe");
                }
            }
        }
    };
    round(300).await;
    let warm_fds = open_file_descriptors(pid);
    let warm_rss = resident_kib(pid);
    round(1_500).await;
    let fds = open_file_descriptors(pid);
    let rss = resident_kib(pid);
    eprintln!("daemon resources: fds {warm_fds} -> {fds}, VmRSS {warm_rss} KiB -> {rss} KiB");
    assert_eq!(
        fds, warm_fds,
        "file descriptors stay constant after warm-up"
    );
    assert!(
        rss < warm_rss + 2_048,
        "RSS grew from {warm_rss} KiB to {rss} KiB"
    );
}
