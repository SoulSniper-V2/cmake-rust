fn main() {
    println!("cargo:rerun-if-changed=src/windows-manifest.xml");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest = std::env::current_dir()
        .expect("package directory")
        .join("src/windows-manifest.xml")
        .to_string_lossy()
        .replace('\\', "/");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    for bin in ["cmake", "ctest", "cpack"] {
        if msvc {
            println!("cargo:rustc-link-arg-bin={bin}=/MANIFEST:EMBED");
            println!("cargo:rustc-link-arg-bin={bin}=/MANIFESTINPUT:{manifest}");
            // Kitware links Windows binaries with a 10 MB stack for
            // CMake_DEFAULT_RECURSION_LIMIT.
            println!("cargo:rustc-link-arg-bin={bin}=/STACK:10000000");
        } else {
            println!("cargo:rustc-link-arg-bin={bin}=-Wl,--stack,10000000");
        }
    }
}
