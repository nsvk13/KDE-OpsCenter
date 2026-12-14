//! A private `dbus-daemon` per test, so tests never touch the user's session
//! bus. Shared with the CLI tests through `#[path]`.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

static NEXT_BUS: AtomicU32 = AtomicU32::new(0);

pub struct TestBus {
    daemon: Child,
    address: String,
    root: PathBuf,
}

impl TestBus {
    pub fn start() -> Self {
        let root = std::env::temp_dir().join(format!(
            "opsdeck-test-{}-{}",
            std::process::id(),
            NEXT_BUS.fetch_add(1, Ordering::Relaxed)
        ));
        let socket_dir = root.join("bus");
        fs::create_dir_all(&socket_dir).expect("create test bus directory");
        let config = root.join("bus.conf");
        fs::write(&config, bus_config(&socket_dir)).expect("write test bus config");
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--print-address=1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon must be on PATH to run D-Bus tests");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("piped stdout"))
            .read_line(&mut address)
            .expect("read the test bus address");
        address.truncate(address.trim_end().len());
        assert!(!address.is_empty(), "dbus-daemon printed no address");
        Self {
            daemon,
            address,
            root,
        }
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    /// Freezes the bus: it keeps accepting connections but answers nothing
    /// until [`TestBus::resume`]. Dropping the bus also ends a frozen one.
    pub fn pause(&self) {
        self.send_signal("-STOP");
    }

    pub fn resume(&self) {
        self.send_signal("-CONT");
    }

    fn send_signal(&self, signal: &str) {
        let status = Command::new("kill")
            .args([signal, &self.daemon.id().to_string()])
            .status()
            .expect("run kill");
        assert!(status.success(), "kill {signal} the test bus");
    }

    /// An empty directory to use as HOME and XDG base for spawned programs.
    pub fn home(&self) -> PathBuf {
        let home = self.root.join("home");
        fs::create_dir_all(&home).expect("create test home");
        home
    }

    pub async fn connect(&self) -> zbus::Connection {
        zbus::connection::Builder::address(self.address())
            .build()
            .await
            .expect("connect to the test bus")
    }

    /// Environment for a child process: nothing from the developer's session.
    pub fn environment(&self) -> Vec<(&'static str, String)> {
        let home = self.home();
        let path = |sub: &str| home.join(sub).display().to_string();
        vec![
            ("DBUS_SESSION_BUS_ADDRESS", self.address.clone()),
            ("HOME", home.display().to_string()),
            ("XDG_CONFIG_HOME", path(".config")),
            ("XDG_DATA_HOME", path(".local/share")),
            ("XDG_CACHE_HOME", path(".cache")),
            ("XDG_STATE_HOME", path(".local/state")),
            ("OPSDECK_LOG", "warn".to_owned()),
        ]
    }
}

impl Drop for TestBus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn bus_config(socket_dir: &Path) -> String {
    format!(
        r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir={}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
        socket_dir.display()
    )
}
