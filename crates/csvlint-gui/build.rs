//! Bettet unter Windows das Programm-Icon (Ressource 1) in die Exe ein; gpui
//! lädt es von dort auch als Fenster-Icon. Auf anderen Plattformen ohne Wirkung.

use std::path::PathBuf;
use std::{env, fs};

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let ico = manifest
        .join("../../assets/csvlint.ico")
        .canonicalize()
        .unwrap();
    println!("cargo:rerun-if-changed={}", ico.display());
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // .rc mit absolutem Pfad, damit rc.exe die Datei unabhängig vom
    // Arbeitsverzeichnis findet
    let rc = PathBuf::from(env::var("OUT_DIR").unwrap()).join("csvlint.rc");
    let path = ico
        .to_string_lossy()
        .replace("\\\\?\\", "")
        .replace('\\', "/");
    fs::write(&rc, format!("1 ICON \"{path}\"\n")).unwrap();
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
