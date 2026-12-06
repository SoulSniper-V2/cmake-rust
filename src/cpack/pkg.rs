//! `cmCPackPKGGenerator` and `cmCPackProductBuildGenerator`: macOS
//! installer packages made with pkgbuild and productbuild.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use super::{Component, ComponentGroup, Generator, Logger, option, set_if_not_set, set_option};
use crate::generator::extra::xml::XmlWriter;
use crate::interp::Interp;
use crate::util;

fn find_program(name: &str) -> Option<String> {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':')
        .filter(|dir| !dir.is_empty())
        .map(|dir| format!("{dir}/{name}"))
        .find(|candidate| Path::new(candidate).is_file())
}

/// `cmCPackProductBuildGenerator::InitializeInternal`.
pub(super) fn initialize(interp: &mut Interp, log: &mut Logger) -> bool {
    set_if_not_set(interp, "CPACK_PACKAGING_INSTALL_PREFIX", "/Applications");
    let Some(pkgbuild) = find_program("pkgbuild") else {
        log.error("Cannot find pkgbuild executable");
        return false;
    };
    set_if_not_set(interp, "CPACK_COMMAND_PKGBUILD", &pkgbuild);
    let Some(productbuild) = find_program("productbuild") else {
        log.error("Cannot find productbuild executable");
        return false;
    };
    set_if_not_set(interp, "CPACK_COMMAND_PRODUCTBUILD", &productbuild);
    log.debug("cmCPackPKGGenerator::Initialize()");
    true
}

/// `cmCPackPKGGenerator::GetPackageName`.
fn package_name(interp: &Interp, component: &Component) -> String {
    if component.archive_file.is_empty() {
        let packages_dir = format!(
            "{}.dummy",
            option(interp, "CPACK_TEMPORARY_DIRECTORY").unwrap_or_default()
        );
        let name = util::filename_name(&packages_dir).to_owned();
        let stem = name
            .rsplit_once('.')
            .map_or(name.as_str(), |(stem, _)| stem);
        format!("{stem}-{}.pkg", component.name)
    } else {
        format!("{}.pkg", component.archive_file)
    }
}

/// `cmCPackProductBuildGenerator::PackageFiles`.
pub(super) fn package_files(
    generator: &mut Generator,
    interp: &mut Interp,
    log: &mut Logger,
) -> bool {
    let package_dir = option(interp, "CPACK_TEMPORARY_DIRECTORY").unwrap_or_default();
    let base_package_dir = format!("{package_dir}/Contents/Packages");
    if fs::create_dir_all(&base_package_dir).is_err() {
        log.error(&format!(
            "Problem creating component packages directory: {base_package_dir}"
        ));
        return false;
    }
    let toplevel = generator.toplevel.clone();
    if generator.wants_components(interp) {
        let components: Vec<Component> = generator.components.values().cloned().collect();
        for component in &components {
            let dir = format!("{toplevel}/{}", component.name);
            if !component_package(
                interp,
                log,
                &base_package_dir,
                &package_name(interp, component),
                &dir,
                Some(component),
            ) {
                return false;
            }
        }
    } else {
        let name = option(interp, "CPACK_PACKAGE_NAME").unwrap_or_default();
        if !component_package(interp, log, &base_package_dir, &name, &toplevel, None) {
            return false;
        }
    }
    let res_dir = format!("{package_dir}/Contents");
    if let Some(user) = option(interp, "CPACK_PRODUCTBUILD_RESOURCES_DIR")
        && !copy_directory(Path::new(&user), Path::new(&res_dir))
    {
        log.error("Problem copying the resource files");
        return false;
    }
    if !["License", "ReadMe", "Welcome"]
        .iter()
        .all(|name| copy_create_resource_file(interp, log, name, &res_dir))
    {
        log.error("Problem copying the License, ReadMe and Welcome files");
        return false;
    }
    write_distribution_file(generator, interp, log, &package_dir, "PRODUCTBUILD");
    let get = |name: &str| option(interp, name).unwrap_or_default();
    let mut command = format!(
        "{} --distribution \"{package_dir}/Contents/distribution.dist\" --package-path \"{package_dir}/Contents/Packages\" --resources \"{res_dir}\" --version \"{}\"",
        get("CPACK_COMMAND_PRODUCTBUILD"),
        get("CPACK_PACKAGE_VERSION")
    );
    if let Some(identifier) =
        option(interp, "CPACK_PRODUCTBUILD_IDENTIFIER").filter(|v| !v.is_empty())
    {
        command.push_str(&format!(" --identifier \"{identifier}\""));
    }
    if let Some(identity) =
        option(interp, "CPACK_PRODUCTBUILD_IDENTITY_NAME").filter(|v| !v.is_empty())
    {
        command.push_str(&format!(" --sign \"{identity}\""));
    }
    if let Some(keychain) =
        option(interp, "CPACK_PRODUCTBUILD_KEYCHAIN_PATH").filter(|v| !v.is_empty())
    {
        command.push_str(&format!(" --keychain \"{keychain}\""));
    }
    command.push_str(&format!(
        " \"{}\"",
        generator
            .package_file_names
            .first()
            .cloned()
            .unwrap_or_default()
    ));
    run_product_build(interp, log, &command)
}

fn copy_directory(source: &Path, target: &Path) -> bool {
    if fs::create_dir_all(target).is_err() {
        return false;
    }
    let Ok(entries) = fs::read_dir(source) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let destination = target.join(entry.file_name());
        let ok = if path.is_dir() {
            copy_directory(&path, &destination)
        } else {
            fs::copy(&path, &destination).is_ok()
        };
        if !ok {
            return false;
        }
    }
    true
}

/// `RunProductBuild`.
fn run_product_build(interp: &Interp, log: &mut Logger, command: &str) -> bool {
    let log_file = format!(
        "{}/ProductBuildOutput.log",
        option(interp, "CPACK_TOPLEVEL_DIRECTORY").unwrap_or_default()
    );
    log.verbose(&format!("Execute: {command}"));
    let args = util::parse_unix_command_line(command);
    let result = args
        .split_first()
        .and_then(|(program, rest)| std::process::Command::new(program).args(rest).output().ok());
    log.verbose("Done running command");
    let (success, output) = match result {
        Some(output) => {
            let mut text = crate::bytes::decode(&output.stdout);
            text.push_str(&crate::bytes::decode(&output.stderr));
            (output.status.success(), text)
        }
        None => (false, String::new()),
    };
    if !success {
        let _ = fs::write(
            &log_file,
            format!("# Run command: {command}\n# Output:\n{output}\n"),
        );
        log.error(&format!(
            "Problem running command: {command}\nPlease check {log_file} for errors"
        ));
        return false;
    }
    true
}

/// `GenerateComponentPackage`.
fn component_package(
    interp: &Interp,
    log: &mut Logger,
    package_file_dir: &str,
    package_file_name: &str,
    package_dir: &str,
    component: Option<&Component>,
) -> bool {
    let package_file = format!("{package_file_dir}/{package_file_name}");
    log.output(&format!("-   Building component package: {package_file}"));
    let script = |name: &str| {
        let mut variable = format!("CPACK_{name}_");
        if let Some(component) = component {
            variable.push_str(&component.name.to_ascii_uppercase());
            variable.push('_');
        }
        variable.push_str("SCRIPT");
        option(interp, &variable)
    };
    let preflight = script("PREFLIGHT");
    let postflight = script("POSTFLIGHT");
    let mut res_dir = package_file_dir.to_owned();
    if let Some(component) = component {
        res_dir.push('/');
        res_dir.push_str(&component.name);
    }
    let script_dir = format!("{res_dir}/scripts");
    if fs::create_dir_all(&script_dir).is_err() {
        log.error(&format!(
            "Problem creating installer directory: {script_dir}"
        ));
        return false;
    }
    for (source, name) in [(preflight, "preinstall"), (postflight, "postinstall")] {
        if let Some(source) = source {
            copy_install_script(log, &script_dir, &source, name);
        }
    }
    let get = |name: &str| option(interp, name).unwrap_or_default();
    let mut id = option(interp, "CPACK_PRODUCTBUILD_IDENTIFIER").unwrap_or_else(|| {
        format!(
            "com.{}.{}",
            get("CPACK_PACKAGE_VENDOR"),
            get("CPACK_PACKAGE_NAME")
        )
    });
    if let Some(component) = component {
        id.push('.');
        id.push_str(&component.name);
    }
    let mut command = format!(
        "{} --root \"{package_dir}\" --identifier \"{id}\" --scripts \"{script_dir}\" --version \"{}\" --install-location \"/\"",
        get("CPACK_COMMAND_PKGBUILD"),
        get("CPACK_PACKAGE_VERSION")
    );
    if let Some(identity) = option(interp, "CPACK_PKGBUILD_IDENTITY_NAME").filter(|v| !v.is_empty())
    {
        command.push_str(&format!(" --sign \"{identity}\""));
    }
    if let Some(keychain) = option(interp, "CPACK_PKGBUILD_KEYCHAIN_PATH").filter(|v| !v.is_empty())
    {
        command.push_str(&format!(" --keychain \"{keychain}\""));
    }
    command.push_str(&format!(" \"{package_file}\""));
    if let Some(component) = component.filter(|component| !component.plist.is_empty()) {
        command.push_str(&format!(" --component-plist \"{}\"", component.plist));
    }
    run_product_build(interp, log, &command)
}

/// `CopyInstallScript`.
fn copy_install_script(log: &mut Logger, dir: &str, script: &str, name: &str) {
    let destination = format!("{dir}/{name}");
    let _ = fs::copy(script, &destination);
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(&destination, fs::Permissions::from_mode(0o777));
    log.verbose(&format!("copy script : {script}\ninto {destination}"));
}

/// `FindTemplate`.
fn find_template(interp: &Interp, name: &str) -> String {
    for dir in super::list_option(interp, "CMAKE_MODULE_PATH") {
        let path = format!("{dir}/{name}");
        if Path::new(&path).exists() {
            return path;
        }
    }
    let modules = format!("{}/Modules/{name}", interp.cmake_root);
    if Path::new(&modules).exists() {
        return modules;
    }
    let internal = format!("{}/Modules/Internal/CPack/{name}", interp.cmake_root);
    if Path::new(&internal).exists() {
        internal
    } else {
        String::new()
    }
}

/// `CopyCreateResourceFile`.
fn copy_create_resource_file(interp: &mut Interp, log: &mut Logger, name: &str, dir: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    let variable = format!("CPACK_RESOURCE_FILE_{upper}");
    let Some(input) = option(interp, &variable) else {
        log.error(&format!(
            "CPack option: {variable} not specified. It should point to {name}.rtf, {name}.html, or {name}.txt file"
        ));
        return false;
    };
    if !Path::new(&input).exists() {
        log.error(&format!("Cannot find {name} resource file: {input}"));
        return false;
    }
    let extension = util::filename_last_extension(&input);
    if !matches!(extension.as_str(), ".rtfd" | ".rtf" | ".html" | ".txt") {
        log.error(&format!(
            "Bad file extension specified: {extension}. Currently only .rtfd, .rtf, .html, and .txt files allowed."
        ));
        return false;
    }
    let destination = format!("{dir}/{name}{extension}");
    set_option(
        interp,
        &format!("CPACK_RESOURCE_FILE_{upper}_NOPATH"),
        &format!("{name}{extension}"),
    );
    log.verbose(&format!("Configure file: {input} to {destination}"));
    crate::commands::configure_file::configure_file_at_only(interp, &input, &destination);
    true
}

/// `cmSystemTools::EncodeURL` without escaping slashes.
fn encode_url(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'+' | b'?' | b'\\' | b'&' | b' ' | b'=' | b'%' => {
                out.push_str(&format!("%{byte:02X}"))
            }
            _ => out.push(byte as char),
        }
    }
    out
}

/// `WriteDistributionFile`.
fn write_distribution_file(
    generator: &Generator,
    interp: &mut Interp,
    log: &mut Logger,
    metapackage: &str,
    gen_name: &str,
) {
    let template = find_template(interp, "CPack.distribution.dist.in");
    if template.is_empty() {
        log.error(&format!("Cannot find input file: {template}"));
        return;
    }
    let distribution = format!("{metapackage}/Contents/distribution.dist");
    let domains_off = util::is_off_opt(option(interp, "CPACK_PRODUCTBUILD_DOMAINS").as_deref());
    let mut x = XmlWriter::with_level(1);
    x.start_element("options");
    x.attribute("allow-external-scripts", "no");
    x.attribute("customize", "allow");
    if domains_off {
        x.attribute("rootVolumeOnly", "false");
    }
    x.end_element();
    // CreateDomains.
    if !domains_off {
        let param = |name: &str| option(interp, name);
        x.start_element("domains");
        x.attribute(
            "enable_anywhere",
            if param("CPACK_PRODUCTBUILD_DOMAINS_ANYWHERE").is_some_and(|v| util::is_off(&v)) {
                "false"
            } else {
                "true"
            },
        );
        x.attribute(
            "enable_currentUserHome",
            if param("CPACK_PRODUCTBUILD_DOMAINS_USER").is_some_and(|v| util::is_on(&v)) {
                "true"
            } else {
                "false"
            },
        );
        x.attribute(
            "enable_localSystem",
            if param("CPACK_PRODUCTBUILD_DOMAINS_ROOT").is_some_and(|v| util::is_off(&v)) {
                "false"
            } else {
                "true"
            },
        );
        x.end_element();
    }

    let mut c = XmlWriter::with_level(1);
    c.start_element("choices-outline");
    for group in generator.groups.values() {
        if group.parent_group.is_none() {
            choice_outline(generator, group, &mut c);
        }
    }
    for (name, component) in &generator.components {
        if component.group.is_none() {
            c.start_element("line");
            c.attribute("choice", &format!("{name}Choice"));
            c.content("");
            c.end_element();
        }
    }
    c.end_element();
    for group in generator.groups.values() {
        c.start_element("choice");
        c.attribute("id", &format!("{}Choice", group.name));
        c.attribute("title", &group.display_name);
        c.attribute("start_selected", "true");
        c.attribute("start_enabled", "true");
        c.attribute("start_visible", "true");
        if !group.description.is_empty() {
            c.attribute("description", &group.description);
        }
        c.end_element();
    }
    for component in generator.components.values() {
        component_choice(generator, interp, component, &mut c, domains_off);
    }
    for theme in [None, Some("darkAqua")] {
        create_background(interp, log, theme, metapackage, gen_name, &mut c);
    }
    set_option(interp, "CPACK_PACKAGEMAKER_CHOICES", &c.out);
    set_option(
        interp,
        "CPACK_APPLE_PKG_INSTALLER_CONTENT",
        &format!("{}    {}", x.out, c.out),
    );
    crate::commands::configure_file::configure_file_at_only(interp, &template, &distribution);
}

/// `CreateChoiceOutline`.
fn choice_outline(generator: &Generator, group: &ComponentGroup, x: &mut XmlWriter) {
    x.start_element("line");
    x.attribute("choice", &format!("{}Choice", group.name));
    for subgroup in generator
        .groups
        .values()
        .filter(|sub| sub.parent_group.as_deref() == Some(group.name.as_str()))
    {
        choice_outline(generator, subgroup, x);
    }
    for component in &group.components {
        x.start_element("line");
        x.attribute("choice", &format!("{component}Choice"));
        x.content("");
        x.end_element();
    }
    x.end_element();
}

/// `CreateChoice` for a component.
fn component_choice(
    generator: &Generator,
    interp: &Interp,
    component: &Component,
    x: &mut XmlWriter,
    domains_off: bool,
) {
    let get = |name: &str| option(interp, name).unwrap_or_default();
    let package_id = match option(interp, "CPACK_PRODUCTBUILD_IDENTIFIER") {
        Some(identifier) => format!("{identifier}.{}", component.name),
        None => format!(
            "com.{}.{}.{}",
            get("CPACK_PACKAGE_VENDOR"),
            get("CPACK_PACKAGE_NAME"),
            component.name
        ),
    };
    x.start_element("choice");
    x.attribute("id", &format!("{}Choice", component.name));
    x.attribute("title", &component.display_name);
    x.attribute(
        "start_selected",
        if component.disabled_by_default && !component.required {
            "false"
        } else {
            "true"
        },
    );
    x.attribute(
        "start_enabled",
        if component.required { "false" } else { "true" },
    );
    x.attribute(
        "start_visible",
        if component.hidden { "false" } else { "true" },
    );
    if !component.description.is_empty() {
        x.attribute("description", &component.description);
    }
    let reverse = |name: &str| -> Vec<String> {
        generator
            .components
            .values()
            .filter(|other| other.dependencies.iter().any(|dep| dep == name))
            .map(|other| other.name.clone())
            .collect()
    };
    if !component.dependencies.is_empty() || !reverse(&component.name).is_empty() {
        let mut selected = String::from("my.choice.selected");
        fn depends(
            generator: &Generator,
            name: &str,
            visited: &mut BTreeSet<String>,
            out: &mut String,
        ) {
            if !visited.insert(name.to_owned()) {
                return;
            }
            if let Some(component) = generator.components.get(name) {
                for dep in &component.dependencies {
                    out.push_str(&format!(" && choices['{dep}Choice'].selected"));
                    depends(generator, dep, visited, out);
                }
            }
        }
        fn reverse_depends(
            generator: &Generator,
            name: &str,
            visited: &mut BTreeSet<String>,
            out: &mut String,
        ) {
            if !visited.insert(name.to_owned()) {
                return;
            }
            let dependents: Vec<String> = generator
                .components
                .values()
                .filter(|other| other.dependencies.iter().any(|dep| dep == name))
                .map(|other| other.name.clone())
                .collect();
            for dependent in dependents {
                out.push_str(&format!(" || choices['{dependent}Choice'].selected"));
                reverse_depends(generator, &dependent, visited, out);
            }
        }
        depends(
            generator,
            &component.name,
            &mut BTreeSet::new(),
            &mut selected,
        );
        reverse_depends(
            generator,
            &component.name,
            &mut BTreeSet::new(),
            &mut selected,
        );
        x.attribute("selected", &selected);
    }
    x.start_element("pkg-ref");
    x.attribute("id", &package_id);
    x.end_element();
    x.end_element();
    let location = format!("Contents/Packages/{}", package_name(interp, component));
    let dir = format!(
        "{}/{}{}",
        get("CPACK_TEMPORARY_DIRECTORY"),
        component.name,
        get("CPACK_PACKAGING_INSTALL_PREFIX")
    );
    // GetInstalledSizeInKbytes.
    let size: u64 = component
        .files
        .iter()
        .map(|file| fs::metadata(format!("{dir}/{file}")).map_or(0, |meta| meta.len()))
        .sum();
    let kbytes = ((size + 512) / 1024).max(1);
    x.start_element("pkg-ref");
    x.attribute("id", &package_id);
    x.attribute("version", &get("CPACK_PACKAGE_VERSION"));
    x.attribute("installKBytes", &kbytes.to_string());
    if domains_off {
        x.attribute("auth", "Admin");
    }
    x.attribute("onConclusion", "None");
    if component.downloaded {
        x.content(&get("CPACK_DOWNLOAD_SITE"));
        x.content(&package_name(interp, component));
    } else {
        x.content("file:./");
        x.content(&encode_url(&location));
    }
    x.end_element();
}

/// `CreateBackground`.
fn create_background(
    interp: &Interp,
    log: &mut Logger,
    theme: Option<&str>,
    metapackage: &str,
    gen_name: &str,
    x: &mut XmlWriter,
) {
    let base = match theme {
        Some(theme) => format!("CPACK_{gen_name}_BACKGROUND_{}", theme.to_ascii_uppercase()),
        None => format!("CPACK_{gen_name}_BACKGROUND"),
    };
    let Some(file) = option(interp, &base) else {
        return;
    };
    if !Path::new(&format!("{metapackage}/Contents/{file}")).exists() {
        log.error(&format!(
            "Background image doesn't exist in the resource directory: {file}"
        ));
        return;
    }
    match theme {
        Some(theme) => x.start_element(&format!("background-{theme}")),
        None => x.start_element("background"),
    }
    x.attribute("file", &file);
    for (suffix, attribute) in [
        ("_ALIGNMENT", "alignment"),
        ("_SCALING", "scaling"),
        ("_MIME_TYPE", "mime-type"),
        ("_UTI", "uti"),
    ] {
        if let Some(value) = option(interp, &format!("{base}{suffix}")) {
            x.attribute(attribute, &value);
        }
    }
    x.end_element();
}
