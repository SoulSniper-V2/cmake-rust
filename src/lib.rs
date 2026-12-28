//! cmake-rust: an independent implementation of CMake in Rust.

mod apple;
mod build_database;
mod bytes;
mod cache;
mod carchive;
#[cfg(target_os = "linux")]
mod check_cache;
pub mod cli;
mod cmcmd;
mod cmelf;
mod cmregex;
mod commands;
mod condition;
mod configure;
mod configure_log;
mod debugger;
mod dirvars;
mod dylib;
mod fasthash;
mod fileapi;
mod flow;
mod fsutil;
mod generator;
#[allow(dead_code)]
mod genex;
mod help;
mod install_model;
mod install_script;
mod instrumentation;
mod interp;
mod kwsys_copy;
mod languages;
mod lexer;
#[cfg(target_os = "macos")]
mod macho;
mod messages;
mod outconv;
mod package_info;
mod pathresolver;
mod pkgconfig;
mod platform;
mod policy;
mod policy_table;
mod presets;
pub mod profiling;
pub mod properties;
mod props;
mod sarif;
mod state;
pub mod stdio;
mod timeutil;
mod util;

pub mod cpack;
mod ctest;

pub fn cmake_main() -> i32 {
    stdio::init();
    let code = cli::main();
    profiling::finish();
    code
}

pub fn ctest_main() -> i32 {
    stdio::init();
    ctest::main()
}
