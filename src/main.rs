//! cmake-rust: an independent implementation of CMake in Rust.

fn main() {
    // Rust ignores SIGPIPE by default. Match the Unix cmake CLI when a
    // downstream reader closes early, including writes via println!.
    #[cfg(unix)]
    // SAFETY: restore the default disposition before starting any threads.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    cmake_rust::stdio::init();
    let code = cmake_rust::cli::main();
    // The cmake instance's destructor closes the profiling output.
    cmake_rust::profiling::finish();
    std::process::exit(code);
}
