{
  lib,
  stdenvNoCC,
}:
let
  metadata = lib.importJSON ../plasmoid/package/metadata.json;
in
stdenvNoCC.mkDerivation {
  pname = "opsdeck-plasmoid";
  version = metadata.KPlugin.Version;

  src = lib.fileset.toSource {
    root = ../plasmoid/package;
    fileset = ../plasmoid/package;
  };

  dontConfigure = true;
  dontBuild = true;

  installPhase = ''
    runHook preInstall
    mkdir -p $out/share/plasma/plasmoids/${metadata.KPlugin.Id}
    cp -r . $out/share/plasma/plasmoids/${metadata.KPlugin.Id}/
    runHook postInstall
  '';

  meta = {
    description = "Plasma 6 panel widget for the OpsDeck daemon";
    license = lib.licenses.gpl3Plus;
    platforms = lib.platforms.linux;
  };
}
