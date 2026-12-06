//! Xcode shared schemes and their workspace preferences.

use std::fmt::Write as _;
use std::io;
use std::path::Path;

use super::super::ctx::GenCtx;
use crate::state::{Target, TargetKind};
use crate::util::{is_on_opt, relative_if_under};

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn element(
    out: &mut String,
    level: usize,
    name: &str,
    attrs: &[(&str, &str)],
    contents: Option<&str>,
) {
    let indent = "   ".repeat(level);
    write!(out, "{indent}<{name}").unwrap();
    for (key, value) in attrs {
        write!(out, "\n{indent}   {key}=\"{}\"", xml(value)).unwrap();
    }
    if let Some(contents) = contents {
        if !attrs.is_empty() {
            write!(out, "\n{indent}   ").unwrap();
        }
        writeln!(out, ">\n{contents}{indent}</{name}>").unwrap();
    } else {
        writeln!(out, "/>").unwrap();
    }
}

pub(super) fn write(
    ctx: &GenCtx,
    project: &Path,
    upgrade: &str,
    name: &str,
    product: Option<&str>,
    id: &str,
    target: Option<&Target>,
) -> io::Result<()> {
    let prop = |key| target.and_then(|target| target.props.get(key));
    let default = ctx.config.as_str();
    let release = ctx
        .configs
        .iter()
        .find(|value| value.as_str() == "Release")
        .map_or(default, String::as_str);
    let reference = |out: &mut String, level| {
        let directory = relative_if_under(
            &ctx.interp.makefiles[super::project_root()].source_dir,
            &project.to_string_lossy(),
        );
        element(
            out,
            level,
            "BuildableReference",
            &[
                ("BuildableIdentifier", "primary"),
                ("BlueprintIdentifier", id),
                ("BuildableName", product.unwrap_or(name)),
                ("BlueprintName", name),
                ("ReferencedContainer", &format!("container:{directory}")),
            ],
            None,
        );
    };
    let mut actions = String::new();
    let mut entry = String::new();
    reference(&mut entry, 4);
    let mut entries = String::new();
    element(
        &mut entries,
        3,
        "BuildActionEntry",
        &[
            ("buildForTesting", "YES"),
            ("buildForRunning", "YES"),
            ("buildForProfiling", "YES"),
            ("buildForArchiving", "YES"),
            ("buildForAnalyzing", "YES"),
        ],
        Some(&entry),
    );
    let mut build = String::new();
    element(&mut build, 2, "BuildActionEntries", &[], Some(&entries));
    element(
        &mut actions,
        1,
        "BuildAction",
        &[
            ("parallelizeBuildables", "YES"),
            ("buildImplicitDependencies", "YES"),
        ],
        Some(&build),
    );

    let debugger = "Xcode.DebuggerFoundation.Debugger.LLDB";
    let launcher = "Xcode.DebuggerFoundation.Launcher.LLDB";
    let mut tests = String::from("      <Testables/>\n");
    let mut test_ref = String::new();
    reference(&mut test_ref, 3);
    element(&mut tests, 2, "MacroExpansion", &[], Some(&test_ref));
    tests.push_str("      <AdditionalOptions/>\n");
    element(
        &mut actions,
        1,
        "TestAction",
        &[
            (
                "buildConfiguration",
                prop("XCODE_SCHEME_TEST_CONFIGURATION").unwrap_or(default),
            ),
            ("selectedDebuggerIdentifier", debugger),
            ("selectedLauncherIdentifier", launcher),
            ("shouldUseLaunchSchemeArgsEnv", "YES"),
        ],
        Some(&tests),
    );

    let mut runnable = String::new();
    if target.is_some_and(|target| target.kind == TargetKind::Executable) {
        element(
            &mut runnable,
            2,
            "BuildableProductRunnable",
            &[("runnableDebuggingMode", "0")],
            Some(&test_ref),
        );
    } else {
        element(&mut runnable, 2, "MacroExpansion", &[], Some(&test_ref));
    }
    let working =
        prop("XCODE_SCHEME_WORKING_DIRECTORY").map(|value| ctx.genex(value, target, None));
    let working_flag = if working.is_some() { "YES" } else { "NO" };
    let mut launch = vec![
        (
            "buildConfiguration",
            prop("XCODE_SCHEME_LAUNCH_CONFIGURATION").unwrap_or(default),
        ),
        ("selectedDebuggerIdentifier", debugger),
        ("selectedLauncherIdentifier", launcher),
        (
            "launchStyle",
            if prop("XCODE_SCHEME_LAUNCH_MODE") == Some("WAIT") {
                "1"
            } else {
                "0"
            },
        ),
        ("useCustomWorkingDirectory", working_flag),
        ("ignoresPersistentStateOnLaunch", "NO"),
        (
            "debugDocumentVersioning",
            if prop("XCODE_SCHEME_DEBUG_DOCUMENT_VERSIONING").is_none_or(crate::util::is_on) {
                "YES"
            } else {
                "NO"
            },
        ),
        ("debugServiceExtension", "internal"),
        ("allowLocationSimulation", "YES"),
    ];
    if let Some(working) = working.as_deref() {
        launch.push(("customWorkingDirectory", working));
    }
    for (key, attribute) in [
        ("XCODE_SCHEME_ADDRESS_SANITIZER", "enableAddressSanitizer"),
        (
            "XCODE_SCHEME_ADDRESS_SANITIZER_USE_AFTER_RETURN",
            "enableASanStackUseAfterReturn",
        ),
        ("XCODE_SCHEME_THREAD_SANITIZER", "enableThreadSanitizer"),
        (
            "XCODE_SCHEME_THREAD_SANITIZER_STOP",
            "stopOnEveryThreadSanitizerIssue",
        ),
        (
            "XCODE_SCHEME_UNDEFINED_BEHAVIOUR_SANITIZER",
            "enableUBSanitizer",
        ),
        (
            "XCODE_SCHEME_UNDEFINED_BEHAVIOUR_SANITIZER_STOP",
            "stopOnEveryUBSanitizerIssue",
        ),
    ] {
        if is_on_opt(prop(key)) {
            launch.push((attribute, "YES"));
        }
    }
    let mut launch_contents = runnable.clone();
    launch_contents.push_str("      <AdditionalOptions/>\n");
    element(
        &mut actions,
        1,
        "LaunchAction",
        &launch,
        Some(&launch_contents),
    );
    element(
        &mut actions,
        1,
        "ProfileAction",
        &[
            ("buildConfiguration", release),
            ("shouldUseLaunchSchemeArgsEnv", "YES"),
            ("savedToolIdentifier", ""),
            ("useCustomWorkingDirectory", working_flag),
            ("debugDocumentVersioning", "YES"),
        ],
        Some(&runnable),
    );
    element(
        &mut actions,
        1,
        "AnalyzeAction",
        &[("buildConfiguration", default)],
        None,
    );
    element(
        &mut actions,
        1,
        "ArchiveAction",
        &[
            ("buildConfiguration", release),
            ("revealArchiveInOrganizer", "YES"),
        ],
        None,
    );
    let mut text = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    element(
        &mut text,
        0,
        "Scheme",
        &[("LastUpgradeVersion", upgrade), ("version", "1.3")],
        Some(&actions),
    );
    let path = project
        .join("xcshareddata/xcschemes")
        .join(format!("{name}.xcscheme"));
    crate::fsutil::write_if_different(&path, &text)
}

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
