{
  lib,
  stdenv,
  rustPlatform,
  fetchurl,
  fontconfig,
  freetype,
  glib,
  iproute2,
  jq,
  libGL,
  libxcb,
  libxkbcommon,
  makeBinaryWrapper,
  pkg-config,
  systemd,
  vulkan-loader,
  wayland,
  xdg-utils,
  # Replaces the Mihomo release that Verge is tested with. Not named `mihomo`,
  # which `callPackage` would fill from nixpkgs.
  mihomoPackage ? null,
}:

let
  target = stdenv.hostPlatform.rust.rustcTarget;

  # The release archives pinned by the application. A version bump there needs
  # no change here.
  pinned =
    manifest:
    let
      release = (lib.importJSON manifest).targets.${target};
    in
    fetchurl {
      url = release.download_url;
      sha256 = release.archive_sha256;
    };
  mihomoArchive = pinned ../assets/mihomo/manifest.json;
  tapdArchive = pinned ../assets/tap/manifest.json;

  # GPUI loads these at run time. The development shell needs them too.
  runtimeLibraries = [
    libGL
    vulkan-loader
    wayland
  ];
in
rustPlatform.buildRustPackage {
  pname = "verge";
  inherit ((lib.importTOML ../apps/verge/Cargo.toml).package) version;

  # Excluded rather than listed, so that new crates and assets need no change
  # here.
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.difference ../. (
      lib.fileset.unions (
        map lib.fileset.maybeMissing [
          ../.github
          ../docs
          ../flake.lock
          ../flake.nix
          ../nix
          ../site
          ../target
        ]
      )
    );
  };

  cargoLock = {
    lockFile = ../Cargo.lock;
    # Git dependencies are fetched at their locked revision, so adding or
    # updating one needs no hash here.
    allowBuiltinFetchGit = true;
  };

  cargoBuildFlags = [
    "-p"
    "verge"
    "--bin"
    "verge-gpui"
    "-p"
    "verge-helper"
    "--bin"
    "verge-helper"
  ];

  env.VERGE_BUILD_CHANNEL = "stable";

  # nixpkgs' cargo hook asks for a system AWS-LC. Build the locked sources
  # instead, as the other release builds do.
  preBuild = ''
    export AWS_LC_SYS_USE_SYSTEM=0
  '';

  # The desktop workflow runs the Rust tests.
  doCheck = false;

  nativeBuildInputs = [
    jq
    makeBinaryWrapper
    pkg-config
  ];

  buildInputs = [
    fontconfig
    freetype
    libxcb
    libxkbcommon
    wayland
  ];

  passthru = { inherit runtimeLibraries; };

  # The same layout as the other Linux packages: the application finds its
  # helper and cores next to its own executable.
  postInstall = ''
    mkdir -p $out/lib/verge/{helper,sidecar,bin}
    mv $out/bin/verge-gpui $out/lib/verge/
    mv $out/bin/verge-helper $out/lib/verge/helper/
    printf nix > $out/lib/verge/.verge-package

    install -Dm644 packaging/linux/verge.desktop $out/share/applications/com.zzzgydi.verge.desktop
    substituteInPlace $out/share/applications/com.zzzgydi.verge.desktop \
      --replace-fail /opt/Verge/verge-gpui verge
    install -Dm644 assets/branding/app-icon.svg $out/share/icons/hicolor/scalable/apps/verge.svg
    install -Dm644 -t $out/share/doc/verge LICENSE THIRD_PARTY_NOTICES.md
  '';

  # Everything below runs after stripping, which would change the digests that
  # the application and the helper installer verify.
  postFixup = ''
    patchelf --add-rpath ${lib.makeLibraryPath runtimeLibraries} $out/lib/verge/verge-gpui

    # Not wrapProgram: the application starts itself again through
    # current_exe() and reads the package marker next to it.
    makeWrapper $out/lib/verge/verge-gpui $out/bin/verge \
      --suffix PATH : ${
        lib.makeBinPath [
          glib
          iproute2
          systemd
          xdg-utils
        ]
      }

    gzip -dc ${mihomoArchive} > $out/lib/verge/sidecar/verge-mihomo
    tar -xzOf ${tapdArchive} verge-tapd > $out/lib/verge/bin/verge-tapd
    chmod 755 $out/lib/verge/sidecar/verge-mihomo $out/lib/verge/bin/verge-tapd
    install -m644 ${../assets/mihomo/manifest.json} $out/lib/verge/sidecar/manifest.json
  ''
  + lib.optionalString (mihomoPackage != null) ''
    install -m755 ${lib.getExe mihomoPackage} $out/lib/verge/sidecar/verge-mihomo
    digest=$(sha256sum $out/lib/verge/sidecar/verge-mihomo | cut -c1-64)
    jq --arg version ${lib.escapeShellArg mihomoPackage.version} --arg digest "$digest" \
      '.version = $version | .targets["${target}"].executable_sha256 = $digest' \
      ${../assets/mihomo/manifest.json} > $out/lib/verge/sidecar/manifest.json
  ''
  + ''
    sha256sum $out/lib/verge/helper/verge-helper | cut -c1-64 > $out/lib/verge/helper/verge-helper.sha256
  '';

  doInstallCheck = true;
  installCheckPhase = ''
    runHook preInstallCheck
    verify() {
      echo "$(jq -r '.targets["${target}"].executable_sha256' "$1")  $2" | sha256sum -c -
    }
    verify $out/lib/verge/sidecar/manifest.json $out/lib/verge/sidecar/verge-mihomo
    verify ${../assets/tap/manifest.json} $out/lib/verge/bin/verge-tapd
    $out/bin/verge cli --help | grep -F 'Usage: verge-gpui cli'
    runHook postInstallCheck
  '';

  meta = {
    description = "Desktop proxy client with Mihomo and Verge Tap";
    homepage = "https://github.com/zzzgydi/verge";
    license = lib.licenses.gpl3Plus;
    mainProgram = "verge";
    platforms = [
      "x86_64-linux"
      "aarch64-linux"
    ];
    sourceProvenance = with lib.sourceTypes; [
      fromSource
      binaryNativeCode
    ];
  };
}
