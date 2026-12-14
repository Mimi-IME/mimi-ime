
{ pkgs ? import <nixpkgs> { }
, stdenv ? pkgs.stdenv
, lib ? stdenv.lib
, rustPlatform ? pkgs.rustPlatform
, enableNotifications ? true
, enableTextSuggestion ? true
}:

rustPlatform.buildRustPackage {
  pname = "mimi-ime";
  version = "1.5.0";

  src = ../.;
  nativeBuildInputs = [
    pkgs.pkg-config
    pkgs.makeWrapper
  ];

  buildInputs = [
    pkgs.wayland
    pkgs.libxkbcommon
    pkgs.stdenv.cc.cc.lib
  ];

  buildNoDefaultFeatures = true;

  buildFeatures = lib.optionals enableNotifications [
    "notifications"
  ] ++ lib.optionals enableTextSuggestion [
    "text-suggestion"
  ];

  runtimeDependencies = [
    pkgs.wayland
    pkgs.libxkbcommon
  ];

  cargoLock = {
    lockFile = ../Cargo.lock;
  };

  postInstall = ''
    wrapProgram $out/bin/mimi-ime \
      --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath [
        pkgs.wayland
        pkgs.libxkbcommon
      ]}

    install -Dm644 images/mimi-ime-icon1.svg \
      $out/share/icons/hicolor/scalable/apps/mimi-ime.svg

    ${lib.optionalString enableTextSuggestion ''
      install -Dm644 data/dictionaries/Viet22K.txt \
        $out/share/mimi-ime/dictionaries/Viet22K.txt
    ''}
  '';

  meta = with lib; {
    homepage = "";
    description = "mimi-ime rust";
    license = licenses.mit;
  };
}
