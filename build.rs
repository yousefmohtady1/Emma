fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("slint compile");
    embed_icon();
}

/// Puts the app icon inside the exe, using the resource compiler of the Windows SDK.
fn embed_icon() {
    println!("cargo:rerun-if-changed=assets/emma.rc");
    println!("cargo:rerun-if-changed=assets/emma.ico");
    let kits = std::env::var("ProgramFiles(x86)").map(|p| std::path::PathBuf::from(p).join(r"Windows Kits\10\bin"));
    let rc = kits.ok().and_then(|bin| {
        let mut found: Vec<_> = std::fs::read_dir(bin).ok()?.flatten().map(|d| d.path().join(r"x64\rc.exe")).filter(|p| p.exists()).collect();
        found.sort();
        found.pop()
    });
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default()).join("emma.res");
    let built = rc.is_some_and(|rc| {
        std::process::Command::new(rc).args(["/nologo", "/fo"]).arg(&out).arg("assets/emma.rc").status().is_ok_and(|s| s.success())
    });
    if built {
        println!("cargo:rustc-link-arg-bins={}", out.display());
    } else {
        println!("cargo:warning=rc.exe not found, the exe has no icon");
    }
}
