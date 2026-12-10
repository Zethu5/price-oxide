use std::{env, path::PathBuf};

fn main() {
    let target = env::var("TARGET").unwrap();
    if !target.ends_with("windows-msvc") {
        return;
    }
    println!("cargo:rerun-if-changed=assets/app-icon.rc");
    println!("cargo:rerun-if-changed=assets/app-icon.ico");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("app-icon.res");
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
}
