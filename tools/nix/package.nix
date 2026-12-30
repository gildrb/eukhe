{
  lib,
  stdenv,
  fetchurl,
  autoPatchelfHook,
  makeWrapper,
  python314,
  git,
  onnxruntime,
  release,
}:
let
  system = stdenv.hostPlatform.system;
  asset =
    release.assets.${system}
      or (throw "eukhe ${release.version}: no prebuilt release for ${system}; use packages.${system}.eukhe-from-source");
in
stdenv.mkDerivation {
  pname = "eukhe";
  inherit (release) version;

  src = fetchurl { inherit (asset.xz or asset) url hash; };
  unpackCmd = ''
    mkdir payload
    tar -xf "$curSrc" -C payload
  '';
  sourceRoot = "payload";

  nativeBuildInputs = [
    makeWrapper
  ]
  ++ lib.optionals stdenv.hostPlatform.isLinux [ autoPatchelfHook ];
  buildInputs = lib.optionals stdenv.hostPlatform.isLinux [ stdenv.cc.cc.lib ];

  dontConfigure = true;
  dontBuild = true;
  dontStrip = true;

  installPhase = ''
    runHook preInstall
    payload="$out/libexec/eukhe"
    mkdir -p "$payload" "$out/bin"
    cp -R . "$payload/"
    ${import ./kernel-bytecode.nix { inherit lib python314; } "$payload"}
    makeWrapper "$payload/eukhe" "$out/bin/eukhe" \
      --suffix PATH : ${lib.makeBinPath [ git ]} \
      --set-default ORT_DYLIB_PATH ${lib.getLib onnxruntime}/lib/libonnxruntime${stdenv.hostPlatform.extensions.sharedLibrary}
    runHook postInstall
  '';

  meta = {
    description = "A harness and embeddable core for agents that work toward a goal, within limits, until checks pass";
    homepage = "https://github.com/gildrb/eukhe";
    license = lib.licenses.mit;
    mainProgram = "eukhe";
    platforms = builtins.attrNames release.assets;
    sourceProvenance = [ lib.sourceTypes.binaryNativeCode ];
  };
}
