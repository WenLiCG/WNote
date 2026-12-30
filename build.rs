use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/wnote.rc");
    // Use the existing 64 px PNG frames for the empty editor without
    // embedding a second copy of the full artwork.
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for mode in ["light", "dark"] {
        let path = format!("assets/w-six/c-{mode}.ico");
        println!("cargo:rerun-if-changed={path}");
        let ico = std::fs::read(path).unwrap();
        let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
        let entry = ico[6..]
            .as_chunks::<16>()
            .0
            .iter()
            .take(count)
            .find(|entry| entry[..2] == [64, 64])
            .expect("WNote requires a 64 px icon");
        let len = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
        let png = &ico[offset..offset + len];
        assert!(
            png.starts_with(b"\x89PNG\r\n\x1a\n"),
            "Expected a PNG icon frame"
        );
        std::fs::write(out_dir.join(format!("wnote-{mode}.png")), png).unwrap();
    }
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
    let output = out_dir.join("wnote-res.o");
    let mut command = Command::new(&windres);
    command.current_dir("assets").args([
        "--codepage=65001",
        "--output-format=coff",
        "--target=pe-x86-64",
        "--input=wnote.rc",
    ]);
    for part in ["MAJOR", "MINOR", "PATCH"] {
        let version = env::var(format!("CARGO_PKG_VERSION_{part}")).unwrap();
        command.arg(format!("--define={part}={version}"));
    }
    match command.arg("-o").arg(&output).status() {
        Ok(status) if status.success() => {
            println!("cargo:rustc-link-arg-bin=wnote={}", output.display());
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!(
                "cargo:warning=windres not found. Set WINDRES to embed the WNote icon and version."
            );
        }
        result => panic!("Failed to compile WNote resources with {windres:?}: {result:?}"),
    }
}
