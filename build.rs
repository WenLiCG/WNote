use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/qinote.rc");
    println!("cargo:rerun-if-changed=assets/qinote.ico");
    println!("cargo:rerun-if-env-changed=WINDRES");
    println!("cargo:rerun-if-env-changed=PATH");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("x86_64")
    {
        return;
    }

    let windres = env::var_os("WINDRES")
        .map(PathBuf::from)
        .or_else(|| {
            let linker = PathBuf::from(env::var_os("RUSTC_LINKER")?);
            let tool = linker.with_file_name("windres.exe");
            tool.is_file().then_some(tool)
        })
        .unwrap_or_else(|| "windres".into());
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("qinote-res.o");
    let mut command = Command::new(&windres);
    command.current_dir("assets").args([
        "--codepage=65001",
        "--output-format=coff",
        "--target=pe-x86-64",
        "--input=qinote.rc",
    ]);
    for part in ["MAJOR", "MINOR", "PATCH"] {
        let version = env::var(format!("CARGO_PKG_VERSION_{part}")).unwrap();
        command.arg(format!("--define={part}={version}"));
    }
    match command.arg("-o").arg(&output).status() {
        Ok(status) if status.success() => {
            println!("cargo:rustc-link-arg-bin=qinote={}", output.display());
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!(
                "cargo:warning=windres not found. Set WINDRES to embed the QiNote icon and version."
            );
        }
        result => panic!("Failed to compile QiNote resources with {windres:?}: {result:?}"),
    }
}
