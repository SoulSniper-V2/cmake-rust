//! The Makefile-generator family: `cmGlobalUnixMakefileGenerator3` and its
//! subclasses (NMake, JOM, MinGW, MSYS, Borland, Watcom WMake). Each
//! subclass only changes the settings below in its constructor; the local
//! and target generators consult them (`IsWindowsShell`, `IsNMake`, ...).

/// The settings a Makefile-family generator constructor chooses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MakeFlavor {
    pub name: &'static str,
    /// `FindMakeProgramFile`.
    pub find_make_program_file: &'static str,
    /// `ForceUnixPaths`: forward-slash output paths even on Windows.
    pub force_unix_paths: bool,
    pub tool_supports_color: bool,
    /// `UseLinkScript`: link commands through `cmake -E cmake_link_script`.
    pub use_link_script: bool,
    /// `cmState::SetWindowsShell`.
    pub windows_shell: bool,
    /// `cmState::SetNMake` (NMake and JOM).
    pub nmake: bool,
    pub mingw_make: bool,
    pub msys_shell: bool,
    pub watcom_wmake: bool,
    pub borland_make: bool,
    pub define_windows_null: bool,
    pub pass_makeflags: bool,
    pub unix_cd: bool,
    pub make_silent_flag: &'static str,
    pub tool_supports_long_line_dependencies: bool,
    pub include_directive: &'static str,
    pub line_continue_directive: &'static str,
    pub empty_rule_hack_depends: &'static str,
    pub empty_rule_hack_command: &'static str,
    pub need_symbolic_mark: bool,
    /// Borland's local generator settings.
    pub make_command_escape_target_twice: bool,
    pub borland_make_curly_hack: bool,
}

/// `cmGlobalUnixMakefileGenerator3::cmGlobalUnixMakefileGenerator3`.
const UNIX: MakeFlavor = MakeFlavor {
    name: "Unix Makefiles",
    find_make_program_file: "CMakeUnixFindMake.cmake",
    force_unix_paths: true,
    tool_supports_color: true,
    // `#if defined(_WIN32) || defined(__VMS)`.
    use_link_script: !cfg!(windows),
    windows_shell: false,
    nmake: false,
    mingw_make: false,
    msys_shell: false,
    watcom_wmake: false,
    borland_make: false,
    define_windows_null: false,
    pass_makeflags: false,
    unix_cd: true,
    make_silent_flag: "",
    tool_supports_long_line_dependencies: true,
    include_directive: "include",
    line_continue_directive: "\\\n",
    empty_rule_hack_depends: "",
    empty_rule_hack_command: "",
    need_symbolic_mark: false,
    make_command_escape_target_twice: false,
    borland_make_curly_hack: false,
};

const NMAKE: MakeFlavor = MakeFlavor {
    name: "NMake Makefiles",
    find_make_program_file: "CMakeNMakeFindMake.cmake",
    force_unix_paths: false,
    use_link_script: false,
    windows_shell: true,
    nmake: true,
    define_windows_null: true,
    pass_makeflags: true,
    unix_cd: false,
    make_silent_flag: "/nologo",
    // nmake breaks on '!' in long-line dependencies.
    tool_supports_long_line_dependencies: false,
    ..UNIX
};

const JOM: MakeFlavor = MakeFlavor {
    name: "NMake Makefiles JOM",
    find_make_program_file: "CMakeJOMFindMake.cmake",
    tool_supports_long_line_dependencies: true,
    ..NMAKE
};

const MINGW: MakeFlavor = MakeFlavor {
    name: "MinGW Makefiles",
    find_make_program_file: "CMakeMinGWFindMake.cmake",
    force_unix_paths: true,
    use_link_script: true,
    windows_shell: true,
    mingw_make: true,
    ..UNIX
};

const MSYS: MakeFlavor = MakeFlavor {
    name: "MSYS Makefiles",
    find_make_program_file: "CMakeMSYSFindMake.cmake",
    force_unix_paths: true,
    use_link_script: false,
    msys_shell: true,
    ..UNIX
};

const BORLAND: MakeFlavor = MakeFlavor {
    name: "Borland Makefiles",
    find_make_program_file: "CMakeBorlandFindMake.cmake",
    force_unix_paths: false,
    use_link_script: false,
    windows_shell: true,
    borland_make: true,
    include_directive: "!include",
    define_windows_null: true,
    pass_makeflags: true,
    unix_cd: false,
    tool_supports_long_line_dependencies: false,
    empty_rule_hack_depends: "NUL",
    make_command_escape_target_twice: true,
    borland_make_curly_hack: true,
    ..UNIX
};

const WATCOM: MakeFlavor = MakeFlavor {
    name: "Watcom WMake",
    find_make_program_file: "CMakeFindWMake.cmake",
    // `#ifdef _WIN32`.
    force_unix_paths: !cfg!(windows),
    windows_shell: cfg!(windows),
    watcom_wmake: true,
    include_directive: "!include",
    line_continue_directive: "&\n",
    define_windows_null: true,
    unix_cd: false,
    make_silent_flag: "-h",
    empty_rule_hack_command: "@%null",
    need_symbolic_mark: true,
    ..UNIX
};

/// The Makefile-family generator with this name, if it is one.
pub fn flavor(generator: &str) -> Option<&'static MakeFlavor> {
    [&UNIX, &NMAKE, &JOM, &MINGW, &MSYS, &BORLAND, &WATCOM]
        .into_iter()
        .find(|flavor| flavor.name == generator)
}

/// Whether the generator is `cmGlobalUnixMakefileGenerator3` or a subclass.
pub fn is_makefile_generator(generator: &str) -> bool {
    flavor(generator).is_some()
}
