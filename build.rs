fn main() {
    println!("cargo:rerun-if-changed=src/windows-manifest.xml");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest = std::path::Path::new("src/windows-manifest.xml")
        .canonicalize()
        .expect("windows manifest exists")
        .to_string_lossy()
        .replace('\\', "/");
    for bin in ["cmake", "ctest", "cpack"] {
        println!("cargo:rustc-link-arg-bin={bin}=/MANIFESTINPUT:{manifest}");
    }
}
