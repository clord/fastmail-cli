{
  lib,
  stdenv,
  rustPlatform,
  cacert,
  cmake,
  installShellFiles,
  oniguruma,
  pdfium,
  pkg-config,
}: let
  manifest = (lib.importTOML ./Cargo.toml).package;
in
  rustPlatform.buildRustPackage {
    pname = manifest.name;
    inherit (manifest) version;

    # Only what cargo reads, so editing the README or the flake does not
    # rebuild the crate.
    src = lib.fileset.toSource {
      root = ./.;
      fileset = lib.fileset.unions [./Cargo.toml ./Cargo.lock ./src];
    };

    cargoLock.lockFile = ./Cargo.lock;

    # aws-lc-sys builds its C library with cmake. It is driven by the
    # crate's build script, not by a CMakeLists.txt of ours.
    nativeBuildInputs = [cmake installShellFiles pkg-config];
    dontUseCmakeConfigure = true;

    # nixpkgs tells onig_sys (the tokenizer's regex engine) to link the
    # system library instead of compiling its bundled copy.
    buildInputs = [oniguruma];

    # Tests that build the HTTP client load the system's CA certificates,
    # and the build sandbox has none. cacert's setup hook points
    # SSL_CERT_FILE at its bundle.
    nativeCheckInputs = [cacert];

    env = {
      # kreuzberg's "bundled-pdfium" feature embeds libpdfium in the
      # binary. Left alone, its build script asks the GitHub API for the
      # latest PDFium release and downloads it with curl, which a sandboxed
      # build cannot do and which would not be reproducible anyway. Hand it
      # the library from nixpkgs instead.
      KREUZBERG_PDFIUM_PREBUILT = "${pdfium}";
      # Read before the prebuilt directory is looked at; without it the
      # build script still tries the GitHub API.
      PDFIUM_VERSION = pdfium.version;
    };

    # The embedded library is unpacked into a temporary directory at run
    # time and finds its own libraries (freetype, ICU, ...) through the
    # store paths in its RUNPATH. Name it here so those stay in this
    # package's closure even if the embedded copy is one day compressed and
    # the paths can no longer be seen in the binary.
    postInstall =
      ''
        mkdir -p $out/nix-support
        echo ${pdfium} > $out/nix-support/embedded-pdfium
      ''
      + lib.optionalString (stdenv.buildPlatform.canExecute stdenv.hostPlatform) ''
        installShellCompletion --cmd fastmail-cli \
          --bash <($out/bin/fastmail-cli completions bash) \
          --fish <($out/bin/fastmail-cli completions fish) \
          --zsh <($out/bin/fastmail-cli completions zsh)
      '';

    meta = {
      inherit (manifest) description;
      homepage = manifest.repository;
      license = lib.licenses.mit;
      mainProgram = "fastmail-cli";
      platforms = lib.platforms.linux ++ lib.platforms.darwin;
    };
  }
