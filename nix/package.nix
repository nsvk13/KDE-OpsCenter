{
  lib,
  rustPlatform,
  dbus,
}:
rustPlatform.buildRustPackage {
  pname = "opsdeck";
  inherit ((lib.importTOML ../Cargo.toml).workspace.package) version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../crates
    ];
  };

  cargoLock.lockFile = ../Cargo.lock;

  cargoTestFlags = [ "--workspace" ];

  # The D-Bus integration tests start their own private dbus-daemon.
  nativeCheckInputs = [ dbus ];

  meta = {
    description = "Daemon and CLI that report Kubernetes context, VPN and host health over D-Bus";
    license = lib.licenses.gpl3Plus;
    mainProgram = "opsdeck";
    platforms = lib.platforms.linux;
  };
}
