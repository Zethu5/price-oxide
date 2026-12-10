use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

fn embed_assets(root: &Path, dir: &Path, code: &mut impl Write) -> io::Result<()> {
    let mut paths = fs::read_dir(dir)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.sort_unstable();
    for path in paths {
        if path.is_dir() {
            embed_assets(root, &path, code)?;
        } else if matches!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("png" | "json")
        ) {
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            let name = name.replace('\\', "/");
            writeln!(code, "{name:?} => Some(include_bytes!({path:?})),")?;
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let output_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("assets");
    println!("cargo:rerun-if-changed=assets");
    let mut code = fs::File::create(output_dir.join("assets.rs"))?;
    writeln!(
        code,
        "fn bundled(name: &str) -> Option<&'static [u8]> {{ match name {{"
    )?;
    embed_assets(&root, &root, &mut code)?;
    writeln!(code, "_ => None, }} }}")?;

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
