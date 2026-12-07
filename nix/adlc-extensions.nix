{ pkgs, adlc, src }:

# The adlc-* subcommands (run as `adlc <name>`, see ../tasks/genadl.sh) are the
# rust binaries of the adlc-extensions crate in the ../rust workspace, passed
# here as `src` (the rust directory). They run `adlc ast` to load the ADL, so
# each is wrapped to have adlc on its PATH.
pkgs.rustPlatform.buildRustPackage {
  pname = "protoapp-adlc-tools";
  version = "0.1.0";
  inherit src;
  cargoLock.lockFile = "${src}/Cargo.lock";
  cargoBuildFlags = [ "-p" "adlc-extensions" ];
  cargoTestFlags = [ "-p" "adlc-extensions" ];
  nativeBuildInputs = [ pkgs.makeWrapper ];
  postInstall = ''
    for f in $out/bin/adlc-*; do
      wrapProgram $f --prefix PATH : ${pkgs.lib.makeBinPath [ adlc ]}
    done
  '';
}
