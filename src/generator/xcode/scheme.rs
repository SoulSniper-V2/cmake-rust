//! Xcode shared schemes and their workspace preferences.

use std::io;
use std::path::Path;

use super::super::ctx::GenCtx;
use super::super::extra::xml::XmlWriter;
use crate::state::{Target, TargetKind};
use crate::util::{expand_list, is_on_opt, relative_if_under};

/// A `BuildableReference` target: (BlueprintIdentifier, BuildableName,
/// BlueprintName).
pub(super) struct Buildable<'a> {
    pub id: &'a str,
    pub product: &'a str,
    pub name: &'a str,
}

/// `cmXCodeScheme::WriteXCodeSharedScheme`.
#[allow(clippy::too_many_arguments)]
pub(super) fn write(
    ctx: &GenCtx,
    project: &Path,
    upgrade: &str,
    name: &str,
    product: Option<&str>,
    id: &str,
    target: Option<&Target>,
    tests: &[Buildable<'_>],
) -> io::Result<()> {
    let prop = |key: &str| target.and_then(|target| target.props.get(key));
    let on = |key: &str| is_on_opt(prop(key));
    let container = format!(
        "container:{}",
        relative_if_under(
            &ctx.interp.makefiles[super::project_root()].source_dir,
            &project.to_string_lossy(),
        )
    );
    let this = Buildable {
        id,
        product: product.unwrap_or(name),
        name,
    };
    // FindConfiguration.
    let find = |wanted: &str| -> String {
        if !ctx.configs.iter().any(|config| config == wanted) && !ctx.configs.is_empty() {
            ctx.configs[0].clone()
        } else {
            wanted.to_owned()
        }
    };
    let non_empty = |key: &str, default: &str| {
        prop(key)
            .filter(|value| !value.is_empty())
            .unwrap_or(default)
            .to_owned()
    };
    let executable = target.is_some_and(|target| target.kind == TargetKind::Executable);
    let reference = |x: &mut XmlWriter, buildable: &Buildable<'_>| {
        x.start_element("BuildableReference");
        x.break_attributes();
        x.attribute("BuildableIdentifier", "primary");
        x.attribute("BlueprintIdentifier", buildable.id);
        x.attribute("BuildableName", buildable.product);
        x.attribute("BlueprintName", buildable.name);
        x.attribute("ReferencedContainer", &container);
        x.end_element();
    };
    let runnable = |x: &mut XmlWriter| {
        x.start_element("BuildableProductRunnable");
        x.break_attributes();
        x.attribute("runnableDebuggingMode", "0");
        reference(x, &this);
        x.end_element();
    };
    let working_directory =
        |x: &mut XmlWriter, config: &str| match prop("XCODE_SCHEME_WORKING_DIRECTORY")
            .or_else(|| prop("DEBUGGER_WORKING_DIRECTORY"))
        {
            None => x.attribute("useCustomWorkingDirectory", "NO"),
            Some(value) => {
                x.attribute("useCustomWorkingDirectory", "YES");
                let evaluated = ctx.for_config(config).genex(value, None, None);
                x.attribute("customWorkingDirectory", &evaluated);
            }
        };
    let lldb_init = |x: &mut XmlWriter, config: &str| {
        if let Some(value) = prop("XCODE_SCHEME_LLDB_INIT_FILE").filter(|value| !value.is_empty()) {
            let evaluated = ctx.for_config(config).genex(value, None, None);
            x.attribute("customLLDBInitFile", &evaluated);
        }
    };
    let document_versioning = |x: &mut XmlWriter| {
        let value = prop("XCODE_SCHEME_DEBUG_DOCUMENT_VERSIONING").is_none_or(crate::util::is_on);
        x.attribute("debugDocumentVersioning", if value { "YES" } else { "NO" });
    };

    let mut x = XmlWriter::new();
    x.set_indentation("   ");
    x.start_document("UTF-8");
    x.start_element("Scheme");
    x.break_attributes();
    x.attribute("LastUpgradeVersion", upgrade);
    x.attribute("version", "1.3");
    let launch_configuration = non_empty("XCODE_SCHEME_LAUNCH_CONFIGURATION", "Debug");
    let test_configuration = non_empty("XCODE_SCHEME_TEST_CONFIGURATION", "Debug");

    // WriteBuildAction.
    x.start_element("BuildAction");
    x.break_attributes();
    x.attribute("parallelizeBuildables", "YES");
    x.attribute("buildImplicitDependencies", "YES");
    x.start_element("BuildActionEntries");
    x.start_element("BuildActionEntry");
    x.break_attributes();
    for key in [
        "buildForTesting",
        "buildForRunning",
        "buildForProfiling",
        "buildForArchiving",
        "buildForAnalyzing",
    ] {
        x.attribute(key, "YES");
    }
    reference(&mut x, &this);
    x.end_element();
    x.end_element();
    x.end_element();

    // WriteTestAction.
    let config = find(&test_configuration);
    x.start_element("TestAction");
    x.break_attributes();
    x.attribute("buildConfiguration", &config);
    x.attribute("selectedDebuggerIdentifier", DEBUGGER);
    x.attribute("selectedLauncherIdentifier", LAUNCHER);
    x.attribute("shouldUseLaunchSchemeArgsEnv", "YES");
    lldb_init(&mut x, &config);
    x.start_element("Testables");
    for test in tests {
        x.start_element("TestableReference");
        x.break_attributes();
        x.attribute("skipped", "NO");
        reference(&mut x, test);
        x.end_element();
    }
    x.end_element();
    if !tests.is_empty() || executable {
        x.start_element("MacroExpansion");
        reference(&mut x, &this);
        x.end_element();
    }
    x.start_element("AdditionalOptions");
    x.end_element();
    x.end_element();

    // WriteLaunchAction.
    let config = find(&launch_configuration);
    x.start_element("LaunchAction");
    x.break_attributes();
    x.attribute("buildConfiguration", &config);
    x.attribute("selectedDebuggerIdentifier", DEBUGGER);
    x.attribute("selectedLauncherIdentifier", LAUNCHER);
    x.attribute(
        "launchStyle",
        if prop("XCODE_SCHEME_LAUNCH_MODE") == Some("WAIT") {
            "1"
        } else {
            "0"
        },
    );
    working_directory(&mut x, &config);
    lldb_init(&mut x, &config);
    x.attribute("ignoresPersistentStateOnLaunch", "NO");
    document_versioning(&mut x);
    x.attribute("debugServiceExtension", "internal");
    x.attribute("allowLocationSimulation", "YES");
    if let Some(mode) = prop("XCODE_SCHEME_ENABLE_GPU_FRAME_CAPTURE_MODE") {
        let value = if mode.eq_ignore_ascii_case("Metal") {
            "1"
        } else if mode.eq_ignore_ascii_case("Disabled") {
            "3"
        } else {
            mode
        };
        x.attribute("enableGPUFrameCaptureMode", value);
    }
    let flag = |x: &mut XmlWriter, attribute: &str, key: &str| {
        let set = on(key);
        if set {
            x.attribute(attribute, "YES");
        }
        set
    };
    let address = flag(
        &mut x,
        "enableAddressSanitizer",
        "XCODE_SCHEME_ADDRESS_SANITIZER",
    );
    flag(
        &mut x,
        "enableASanStackUseAfterReturn",
        "XCODE_SCHEME_ADDRESS_SANITIZER_USE_AFTER_RETURN",
    );
    let thread = !address
        && flag(
            &mut x,
            "enableThreadSanitizer",
            "XCODE_SCHEME_THREAD_SANITIZER",
        );
    flag(
        &mut x,
        "stopOnEveryThreadSanitizerIssue",
        "XCODE_SCHEME_THREAD_SANITIZER_STOP",
    );
    flag(
        &mut x,
        "enableUBSanitizer",
        "XCODE_SCHEME_UNDEFINED_BEHAVIOUR_SANITIZER",
    );
    if prop("XCODE_SCHEME_ENABLE_GPU_API_VALIDATION").is_some_and(crate::util::is_off) {
        // Unset means YES, "1" means NO.
        x.attribute("enableGPUValidationMode", "1");
    }
    if prop("XCODE_SCHEME_ENABLE_GPU_SHADER_VALIDATION").is_some_and(crate::util::is_on) {
        // Unset means NO, "2" means YES.
        x.attribute("enableGPUShaderValidationMode", "2");
    }
    flag(
        &mut x,
        "stopOnEveryUBSanitizerIssue",
        "XCODE_SCHEME_UNDEFINED_BEHAVIOUR_SANITIZER_STOP",
    );
    flag(
        &mut x,
        "disableMainThreadChecker",
        "XCODE_SCHEME_DISABLE_MAIN_THREAD_CHECKER",
    );
    flag(
        &mut x,
        "stopOnEveryMainThreadCheckerIssue",
        "XCODE_SCHEME_MAIN_THREAD_CHECKER_STOP",
    );
    if on("XCODE_SCHEME_DEBUG_AS_ROOT") {
        x.attribute("debugAsWhichUser", "root");
    }
    if executable {
        runnable(&mut x);
    } else {
        x.start_element("MacroExpansion");
        reference(&mut x, &this);
        x.end_element();
    }
    if let Some(exe) = prop("XCODE_SCHEME_EXECUTABLE") {
        x.start_element("PathRunnable");
        x.break_attributes();
        x.attribute("runnableDebuggingMode", "0");
        x.attribute("FilePath", exe);
        x.end_element();
    }
    let arguments = expand_list(prop("XCODE_SCHEME_ARGUMENTS").unwrap_or_default(), false);
    if !arguments.is_empty() {
        x.start_element("CommandLineArguments");
        for argument in &arguments {
            x.start_element("CommandLineArgument");
            x.break_attributes();
            x.attribute("argument", argument);
            x.attribute("isEnabled", "YES");
            x.end_element();
        }
        x.end_element();
    }
    let environment = expand_list(prop("XCODE_SCHEME_ENVIRONMENT").unwrap_or_default(), false);
    if !environment.is_empty() {
        x.start_element("EnvironmentVariables");
        for entry in &environment {
            let (key, value) = entry.split_once('=').unwrap_or((entry, ""));
            x.start_element("EnvironmentVariable");
            x.break_attributes();
            x.attribute("key", key);
            x.attribute("value", value);
            x.attribute("isEnabled", "YES");
            x.end_element();
        }
        x.end_element();
    }
    x.start_element("AdditionalOptions");
    let option = |x: &mut XmlWriter, key: &str, value: &str, property: &str| {
        if on(property) {
            x.start_element("AdditionalOption");
            x.break_attributes();
            x.attribute("key", key);
            x.attribute("value", value);
            x.attribute("isEnabled", "YES");
            x.end_element();
        }
    };
    if !thread {
        option(&mut x, "MallocScribble", "", "XCODE_SCHEME_MALLOC_SCRIBBLE");
    }
    if !thread && !address {
        option(
            &mut x,
            "MallocGuardEdges",
            "",
            "XCODE_SCHEME_MALLOC_GUARD_EDGES",
        );
        option(
            &mut x,
            "DYLD_INSERT_LIBRARIES",
            "/usr/lib/libgmalloc.dylib",
            "XCODE_SCHEME_GUARD_MALLOC",
        );
    }
    option(
        &mut x,
        "NSZombieEnabled",
        "YES",
        "XCODE_SCHEME_ZOMBIE_OBJECTS",
    );
    if !thread && !address {
        option(
            &mut x,
            "MallocStackLogging",
            "",
            "XCODE_SCHEME_MALLOC_STACK",
        );
    }
    option(
        &mut x,
        "DYLD_PRINT_APIS",
        "",
        "XCODE_SCHEME_DYNAMIC_LINKER_API_USAGE",
    );
    option(
        &mut x,
        "DYLD_PRINT_LIBRARIES",
        "",
        "XCODE_SCHEME_DYNAMIC_LIBRARY_LOADS",
    );
    x.end_element();
    x.end_element();

    // WriteProfileAction.
    let config = find("Release");
    x.start_element("ProfileAction");
    x.break_attributes();
    x.attribute("buildConfiguration", &config);
    x.attribute("shouldUseLaunchSchemeArgsEnv", "YES");
    x.attribute("savedToolIdentifier", "");
    working_directory(&mut x, &config);
    document_versioning(&mut x);
    if executable {
        runnable(&mut x);
    }
    x.end_element();

    // WriteAnalyzeAction and WriteArchiveAction.
    x.start_element("AnalyzeAction");
    x.break_attributes();
    x.attribute("buildConfiguration", &find("Debug"));
    x.end_element();
    x.start_element("ArchiveAction");
    x.break_attributes();
    x.attribute("buildConfiguration", &find("Release"));
    x.attribute("revealArchiveInOrganizer", "YES");
    x.end_element();
    x.end_element();

    let path = project
        .join("xcshareddata/xcschemes")
        .join(format!("{name}.xcscheme"));
    crate::fsutil::write_if_different(&path, &x.out)
}

const DEBUGGER: &str = "Xcode.DebuggerFoundation.Debugger.LLDB";
const LAUNCHER: &str = "Xcode.DebuggerFoundation.Launcher.LLDB";

pub(super) fn workspace(project: &Path, schemes: bool) -> io::Result<()> {
    let mut text = String::from(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\"\"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
        "<plist version=\"1.0\">\n\t<dict>\n\t\t<key>BuildSystemType</key>\n\t\t<string>Latest</string>\n",
    ));
    if schemes {
        text.push_str(
            "\t\t<key>IDEWorkspaceSharedSettings_AutocreateContextsIfNeeded</key>\n\t\t<false/>\n",
        );
    }
    text.push_str("\t</dict>\n</plist>\n");
    crate::fsutil::write_if_different(
        &project.join("project.xcworkspace/xcshareddata/WorkspaceSettings.xcsettings"),
        &text,
    )
}
