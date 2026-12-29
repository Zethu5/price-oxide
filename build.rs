use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

fn collect_assets(root: &Path, dir: &Path, assets: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_assets(root, &path, assets)?;
        } else if matches!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("png" | "json")
        ) {
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            assets.push((name.replace('\\', "/"), path));
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let output_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("assets");
    println!("cargo:rerun-if-changed=assets");
    let mut assets = Vec::new();
    collect_assets(&root, &root, &mut assets)?;
    assets.sort_unstable();
    let mut code = fs::File::create(output_dir.join("assets.rs"))?;
    writeln!(code, "static BUNDLED: &[(&str, &[u8])] = &[")?;
    for (name, path) in assets {
        writeln!(code, "({name:?}, include_bytes!({path:?})),")?;
    }
    writeln!(code, "];")?;

    let target = env::var("TARGET").unwrap();
    if !target.ends_with("windows-msvc") {
        return Ok(());
    }
    let output = output_dir.join("app-icon.res");
    let status = cc::windows_registry::find(&target, "rc.exe")
        .expect("Install the Windows SDK resource compiler")
        .current_dir("assets")
        .arg("/nologo")
        .arg("/fo")
        .arg(&output)
        .arg("app-icon.rc")
        .status()
        .expect("Cannot start the Windows resource compiler");
    assert!(status.success(), "Cannot compile the app icon");
    println!("cargo:rustc-link-arg={}", output.display());
    Ok(())
}
