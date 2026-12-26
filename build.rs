//! Puts the descriptions in `processes/` and the icon into the program.
use std::fmt::Write;
use std::path::Path;
use std::process::Command;
use std::{env, fs};

#[path = "src/icon.rs"]
mod icon;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icon.rs");
    println!("cargo:rerun-if-changed=processes");
    let out = env::var("OUT_DIR").unwrap();
    let out = Path::new(&out);

    let mut files: Vec<_> = fs::read_dir("processes").unwrap().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml")).collect();
    files.sort();
    let mut code = String::from("const FILES: &[(&str, &str)] = &[\n");
    for p in &files {
        let text = fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        writeln!(code, "({:?}, {text:?}),", p.file_name().unwrap().to_string_lossy()).unwrap();
    }
    code.push_str("];\n");
    fs::write(out.join("processes.rs"), code).unwrap();

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let ico = out.join("usual.ico");
    fs::write(&ico, icon::ico(&[16, 24, 32, 48, 64])).unwrap();
    let rc = out.join("usual.rc");
    let v = env::var("CARGO_PKG_VERSION").unwrap();
    fs::write(&rc, format!(
        "1 ICON \"{}\"\n1 VERSIONINFO\nFILEVERSION {n},0\nPRODUCTVERSION {n},0\nBEGIN\nBLOCK \"StringFileInfo\"\nBEGIN\nBLOCK \"040904B0\"\nBEGIN\nVALUE \"CompanyName\", \"APM Labs\\0\"\nVALUE \"FileDescription\", \"Usual\\0\"\nVALUE \"FileVersion\", \"{v}\\0\"\nVALUE \"ProductName\", \"Usual\\0\"\nVALUE \"ProductVersion\", \"{v}\\0\"\nEND\nEND\nBLOCK \"VarFileInfo\"\nBEGIN\nVALUE \"Translation\", 0x409, 1200\nEND\nEND\n",
        ico.to_string_lossy().replace('\\', "/"), n = v.replace('.', ",")
    )).unwrap();
    let obj = out.join("usual_res.o");
    for tool in ["llvm-windres", "windres", "x86_64-w64-mingw32-windres"] {
        let ok = Command::new(tool).arg("-i").arg(&rc).arg("-o").arg(&obj).args(["-O", "coff"]).status()
            .is_ok_and(|s| s.success());
        if ok {
            println!("cargo:rustc-link-arg-bins={}", obj.display());
            return;
        }
    }
    println!("cargo:warning=no windres found: the program gets no icon");
}
