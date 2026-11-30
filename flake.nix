{
  description = "riso - modular ricing framework";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = { self, nixpkgs, flake-utils }:
    let
      # Shared by the overlay, packages.default and the nixpkgs submission:
      # one derivation, defined once. See packaging/package.nix.
      risoPackage = pkgs: pkgs.callPackage ./packaging/package.nix { };
    in
    {
      overlays.default = final: _prev: {
        riso = risoPackage final;
      };
    }
    // flake-utils.lib.eachDefaultSystem (system:
      let
        pkgs = import nixpkgs { inherit system; };
      in
      {
        packages.default = risoPackage pkgs;
        packages.riso = risoPackage pkgs;

        devShells.default = pkgs.mkShell {
          packages = with pkgs; [
            # toolchain
            cargo
            rustc
            rust-analyzer

            # CI gates
            rustfmt
            clippy

            # coverage reports (just coverage)
            cargo-llvm-cov

            # just conformance runs the upstream shell pipeline, which is bash
            # and awk, from a fresh clone
            bash
            gawk
            git

            # the catalog tests run the real curl, as the package build does
            curl

            # task runner
            just

            # dry-run the GitHub workflow locally (needs docker at run time)
            act
          ];

          RUST_BACKTRACE = "1";
          # nixpkgs rustc has no llvm-tools-preview component
          LLVM_COV = "${pkgs.llvmPackages.llvm}/bin/llvm-cov";
          LLVM_PROFDATA = "${pkgs.llvmPackages.llvm}/bin/llvm-profdata";
        };
      });
}
