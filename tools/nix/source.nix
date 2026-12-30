{
  lib,
  rustPlatform,
  python3,
  python314,
  makeWrapper,
  git,
  onnxruntime,
  stdenv,
  src,
  commit ? null,
}:
rustPlatform.buildRustPackage {
  pname = "eukhe";
  version = (lib.importTOML (src + "/Cargo.toml")).workspace.package.version + "-dev";
  inherit src;
  env = lib.optionalAttrs (commit != null) { EUKHE_BUILD_COMMIT = commit; };

  cargoLock = {
    lockFile = src + "/Cargo.lock";
    outputHashes."crossterm-0.28.1" = "sha256-E0HlWhiJiaINnY3ev05AHKOwEV8VI4D/GCbHSEwmqSo=";
  };
  buildType = "dist";
  cargoBuildFlags = [
    "-p"
    "eukhe-cli"
    "--bin"
    "eukhe"
  ];
  doCheck = false;

  nativeBuildInputs = [
    python3
    makeWrapper
  ];

  postInstall = ''
    payload="$out/libexec/eukhe"
    mkdir -p "$payload/rlm"
    mv "$out/bin/eukhe" "$payload/"
    cp -R src/runtime/kernel/pyproject.toml src/runtime/kernel/requirements-kernel.txt src/runtime/kernel/src "$payload/rlm/"
    cp -R skills "$payload/skills"
    cp LICENSE THIRD-PARTY-NOTICES "$payload/"
    python3 tools/release/bundle_catalog.py generate --out "$payload"
    ${import ./kernel-bytecode.nix { inherit lib python314; } "$payload"}
    makeWrapper "$payload/eukhe" "$out/bin/eukhe" \
      --suffix PATH : ${lib.makeBinPath [ git ]} \
      --set-default ORT_DYLIB_PATH ${lib.getLib onnxruntime}/lib/libonnxruntime${stdenv.hostPlatform.extensions.sharedLibrary}
  '';

  meta = {
    description = "A harness and embeddable core for agents that work toward a goal, within limits, until checks pass";
    homepage = "https://github.com/gildrb/eukhe";
    license = lib.licenses.mit;
    mainProgram = "eukhe";
    platforms = lib.platforms.linux ++ lib.platforms.darwin;
  };
}
