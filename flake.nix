{
  description = "CLI for Fastmail's JMAP API";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";

  outputs = {
    self,
    nixpkgs,
  }: let
    systems = ["x86_64-linux" "aarch64-linux" "aarch64-darwin"];
    forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
  in {
    # For a configuration that wants the package built with its own nixpkgs:
    #   nixpkgs.overlays = [fastmail-cli.overlays.default];
    overlays.default = final: _prev: {
      fastmail-cli = final.callPackage ./package.nix {};
    };

    packages = forAllSystems (pkgs: rec {
      fastmail-cli = pkgs.callPackage ./package.nix {};
      default = fastmail-cli;
    });

    # `nix flake check` builds the package, which runs the test suite, and
    # then starts the installed binary once.
    checks = forAllSystems (pkgs: let
      inherit (self.packages.${pkgs.stdenv.hostPlatform.system}) fastmail-cli;
    in {
      inherit fastmail-cli;
      runs = pkgs.runCommand "fastmail-cli-runs" {nativeBuildInputs = [fastmail-cli];} ''
        fastmail-cli --help > /dev/null
        fastmail-cli --version | grep -F ${fastmail-cli.version}
        touch $out
      '';
    });

    devShells = forAllSystems (pkgs: let
      inherit (self.packages.${pkgs.stdenv.hostPlatform.system}) fastmail-cli;
    in {
      default = pkgs.mkShell {
        inputsFrom = [fastmail-cli];
        packages = [pkgs.clippy pkgs.rustfmt pkgs.rust-analyzer];
        # So that a plain `cargo build` here uses the same PDFium as the
        # package instead of downloading one.
        inherit (fastmail-cli) KREUZBERG_PDFIUM_PREBUILT PDFIUM_VERSION;
      };
    });

    formatter = forAllSystems (pkgs: pkgs.alejandra);
  };
}
