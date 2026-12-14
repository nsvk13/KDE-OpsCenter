{
  description = "OpsDeck: Kubernetes context, VPN and host health in the KDE Plasma panel";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";

  outputs =
    { self, nixpkgs }:
    let
      inherit (nixpkgs) lib;
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = f: lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});

      clippyArgs = [
        "-D"
        "warnings"
        "-W"
        "clippy::redundant_clone"
        "-W"
        "clippy::clone_on_copy"
        "-W"
        "clippy::unnecessary_to_owned"
        "-W"
        "clippy::await_holding_lock"
      ];

      # QML modules the widget imports, plus the modules those import.
      qmlImportPath =
        pkgs:
        lib.makeSearchPath pkgs.kdePackages.qtbase.qtQmlPrefix (
          with pkgs.kdePackages;
          [
            qtdeclarative
            kirigami.unwrapped
            libplasma
            plasma-workspace
            kcmutils
            ki18n
            kconfig
            kcoreaddons
            kitemmodels
            ksvg
            kwindowsystem
            kquickcharts
            qqc2-desktop-style
          ]
        );
    in
    {
      packages = forAllSystems (pkgs: {
        opsdeck = pkgs.callPackage ./nix/package.nix { };
        opsdeck-plasmoid = pkgs.callPackage ./nix/plasmoid.nix { };
        default = self.packages.${pkgs.stdenv.hostPlatform.system}.opsdeck;
      });

      checks = forAllSystems (
        pkgs:
        let
          inherit (self.packages.${pkgs.stdenv.hostPlatform.system}) opsdeck opsdeck-plasmoid;
        in
        {
          inherit opsdeck opsdeck-plasmoid;

          clippy = pkgs.stdenv.mkDerivation {
            name = "opsdeck-clippy";
            inherit (opsdeck) src cargoDeps;
            nativeBuildInputs = [
              pkgs.rustPlatform.cargoSetupHook
              pkgs.cargo
              pkgs.rustc
              pkgs.clippy
            ];
            buildPhase = ''
              runHook preBuild
              cargo clippy --workspace --all-targets --all-features --offline -- ${lib.escapeShellArgs clippyArgs}
              runHook postBuild
            '';
            installPhase = "touch $out";
          };

          rustfmt = pkgs.stdenvNoCC.mkDerivation {
            name = "opsdeck-rustfmt";
            inherit (opsdeck) src;
            nativeBuildInputs = [
              pkgs.cargo
              pkgs.rustfmt
            ];
            buildPhase = ''
              runHook preBuild
              cargo fmt --all -- --check
              runHook postBuild
            '';
            installPhase = "touch $out";
          };

          qmllint =
            pkgs.runCommand "opsdeck-qmllint"
              {
                nativeBuildInputs = [ pkgs.python3 ];
                src = lib.fileset.toSource {
                  root = ./plasmoid;
                  fileset = lib.fileset.unions [
                    ./plasmoid/package
                    ./plasmoid/check-qml.py
                  ];
                };
                QMLLINT = lib.getExe' pkgs.kdePackages.qtdeclarative "qmllint";
                QML_IMPORT_PATH = qmlImportPath pkgs;
              }
              ''
                export HOME=$TMPDIR LANG=C.UTF-8
                python3 $src/check-qml.py $src/package
                touch $out
              '';

          plasmoid-smoke =
            pkgs.runCommand "opsdeck-plasmoid-smoke"
              {
                nativeBuildInputs = [
                  pkgs.dbus
                  pkgs.python3
                  pkgs.kdePackages.plasma-workspace
                ];
                src = lib.fileset.toSource {
                  root = ./.;
                  fileset = lib.fileset.unions [
                    ./scripts/plasmoid-smoke.sh
                    ./scripts/fixture-daemon.py
                    ./scripts/markup-snapshot.json
                    ./plasmoid/package
                  ];
                };
                LANG = "C.UTF-8";
              }
              ''
                bash $src/scripts/plasmoid-smoke.sh ${opsdeck}/bin
                touch $out
              '';

          shellcheck = pkgs.runCommand "opsdeck-shellcheck" { nativeBuildInputs = [ pkgs.shellcheck ]; } ''
            shellcheck ${./scripts/plasmoid-smoke.sh}
            touch $out
          '';

          nixfmt =
            pkgs.runCommand "opsdeck-nixfmt"
              {
                nativeBuildInputs = [ pkgs.nixfmt ];
                src = lib.fileset.toSource {
                  root = ./.;
                  fileset = lib.fileset.fileFilter (file: file.hasExt "nix") ./.;
                };
              }
              ''
                find $src -name '*.nix' -print0 | xargs -0 nixfmt --check
                touch $out
              '';
        }
      );

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          inputsFrom = [ self.packages.${pkgs.stdenv.hostPlatform.system}.opsdeck ];
          packages = [
            pkgs.clippy
            pkgs.rustfmt
            pkgs.rust-analyzer
            pkgs.cargo-audit
            pkgs.gitleaks
            pkgs.dbus
            pkgs.python3
            pkgs.shellcheck
            pkgs.nixfmt
            pkgs.kdePackages.qtdeclarative
            pkgs.kdePackages.kpackage
            pkgs.kdePackages.plasma-sdk
            pkgs.kdePackages.plasma-workspace
            pkgs.kdePackages.plasma-desktop
          ];
          env.RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
          # A terminal inside a running Plasma session inherits the plugin and QML paths of the
          # host's Qt; mixing them with this revision's Qt makes the Plasma tools crash. Host
          # plugins stay reachable through the PATH that nix develop appends; see CONTRIBUTING.md.
          shellHook = ''
            unset QT_PLUGIN_PATH NIXPKGS_QT6_QML_IMPORT_PATH
            export QML_IMPORT_PATH=${qmlImportPath pkgs}
          '';
        };
      });

      formatter = forAllSystems (pkgs: pkgs.nixfmt-tree);
    };
}
