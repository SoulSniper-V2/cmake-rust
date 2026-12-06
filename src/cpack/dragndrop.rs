//! `cmCPackDragNDropGenerator`: macOS disk images made with hdiutil, with an
//! optional software license agreement embedded through `hdiutil udifrez`.

use std::fs;
use std::path::Path;

use super::{Generator, Logger, Method, is_on, option, set_if_not_set};
use crate::interp::Interp;

/// The default `LPic` resource of the old (single license) SLA style.
const DEFAULT_LPIC: [u16; 53] = [
    0x0002, 0x0011, 0x0003, 0x0001, 0x0000, 0x0000, 0x0002, 0x0000, 0x0008, 0x0003, 0x0000, 0x0001,
    0x0004, 0x0000, 0x0004, 0x0005, 0x0000, 0x000E, 0x0006, 0x0001, 0x0005, 0x0007, 0x0000, 0x0007,
    0x0008, 0x0000, 0x0047, 0x0009, 0x0000, 0x0034, 0x000A, 0x0001, 0x0035, 0x000B, 0x0001, 0x0020,
    0x000C, 0x0000, 0x0011, 0x000D, 0x0000, 0x005B, 0x0004, 0x0000, 0x0033, 0x000F, 0x0001, 0x000C,
    0x0010, 0x0000, 0x000B, 0x000E, 0x0000,
];

const DEFAULT_MENU: [&str; 9] = [
    "English",
    "Agree",
    "Disagree",
    "Print",
    "Save...",
    "You agree to the License Agreement terms when you click the \"Agree\" button.",
    "Software License Agreement",
    "This text cannot be saved.  This disk may be full or locked, or the file may be locked.",
    "Unable to print.  Make sure you have selected a printer.",
];

/// `RezDict`.
struct RezDict {
    name: String,
    id: usize,
    data: Vec<u8>,
}

/// `RezArray`.
struct RezArray {
    key: &'static str,
    entries: Vec<RezDict>,
}

/// `RezDoc`.
struct RezDoc {
    lpic: RezArray,
    menu: RezArray,
    text: RezArray,
    rtf: RezArray,
}

/// `cmSystemTools::FindProgram(name, paths)`: the PATH, then `paths`.
fn find_program(name: &str, paths: &[&str]) -> Option<String> {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':')
        .filter(|dir| !dir.is_empty())
        .map(str::to_owned)
        .chain(paths.iter().map(|dir| (*dir).to_owned()))
        .map(|dir| format!("{dir}/{name}"))
        .find(|candidate| {
            Path::new(candidate).is_file()
                && fs::metadata(candidate).is_ok_and(|meta| {
                    use std::os::unix::fs::PermissionsExt;
                    meta.permissions().mode() & 0o111 != 0
                })
        })
}

/// `InitializeInternal`.
pub(super) fn initialize(generator: &mut Generator, interp: &mut Interp, log: &mut Logger) -> bool {
    // Starting with Xcode 4.3, look in "/Applications/Xcode.app" first.
    let paths = [
        "/Applications/Xcode.app/Contents/Developer/Tools",
        "/Developer/Tools",
    ];
    let Some(hdiutil) = find_program("hdiutil", &[]) else {
        log.error("Cannot locate hdiutil command");
        return false;
    };
    set_if_not_set(interp, "CPACK_COMMAND_HDIUTIL", &hdiutil);
    let Some(setfile) = find_program("SetFile", &paths) else {
        log.error("Cannot locate SetFile command");
        return false;
    };
    set_if_not_set(interp, "CPACK_COMMAND_SETFILE", &setfile);
    let Some(rez) = find_program("Rez", &paths) else {
        log.error("Cannot locate Rez command");
        return false;
    };
    set_if_not_set(interp, "CPACK_COMMAND_REZ", &rez);

    if let Some(directory) = option(interp, "CPACK_DMG_SLA_DIR") {
        generator.sla_directory = directory.clone();
        if !directory.is_empty()
            && is_on(interp, "CPACK_DMG_SLA_USE_RESOURCE_FILE_LICENSE")
            && let Some(license) = option(interp, "CPACK_RESOURCE_FILE_LICENSE")
            && !license.is_empty()
            && !license.contains("CPack.GenericLicense.txt")
        {
            log.output(
                "Both CPACK_DMG_SLA_DIR and CPACK_RESOURCE_FILE_LICENSE specified, using CPACK_RESOURCE_FILE_LICENSE as a license for all languages.",
            );
            generator.single_license = true;
        }
        let Some(languages) = option(interp, "CPACK_DMG_SLA_LANGUAGES") else {
            log.error(
                "CPACK_DMG_SLA_DIR set but no languages defined (set CPACK_DMG_SLA_LANGUAGES)",
            );
            return false;
        };
        if !Path::new(&directory).exists() {
            log.error("CPACK_DMG_SLA_DIR does not exist");
            return false;
        }
        let languages = crate::util::expand_list(&languages, false);
        if languages.is_empty() {
            log.error("CPACK_DMG_SLA_LANGUAGES set but empty");
            return false;
        }
        for language in &languages {
            let license = format!("{directory}/{language}.license.txt");
            let license_rtf = format!("{directory}/{language}.license.rtf");
            if !generator.single_license
                && !Path::new(&license).exists()
                && !Path::new(&license_rtf).exists()
            {
                log.error(&format!(
                    "Missing license file {language}.license.txt / {language}.license.rtf"
                ));
                return false;
            }
            let menu = format!("{directory}/{language}.menu.txt");
            if !Path::new(&menu).exists() {
                log.error(&format!("Missing menu file {language}.menu.txt"));
                return false;
            }
        }
    }
    true
}

/// `GetComponentInstallSuffix`.
pub(super) fn component_install_suffix(
    generator: &Generator,
    interp: &Interp,
    component: &str,
) -> String {
    let package_file_name = option(interp, "CPACK_PACKAGE_FILE_NAME").unwrap_or_default();
    match generator.method {
        Method::OnePackage => return "ALL_IN_ONE".to_owned(),
        Method::OnePackagePerGroup => {
            let var = format!("CPACK_COMPONENT_{}_GROUP", component.to_ascii_uppercase());
            if let Some(group) = option(interp, &var) {
                return generator.component_package_file_name(
                    interp,
                    &package_file_name,
                    &group,
                    true,
                );
            }
        }
        Method::OnePackagePerComponent => {}
    }
    let var = format!("CPACK_DMG_{}_FILE_NAME", component.to_ascii_uppercase());
    if let Some(value) = option(interp, &var) {
        return value;
    }
    generator.component_package_file_name(interp, &package_file_name, component, false)
}

/// `RunCommand`.
fn run_command(command: &str, log: &mut Logger) -> Result<String, String> {
    let args = crate::util::parse_unix_command_line(command);
    let Some((program, rest)) = args.split_first() else {
        log.error(&format!("Error executing: {command}"));
        return Err(String::new());
    };
    match std::process::Command::new(program).args(rest).output() {
        Ok(output) => {
            let mut text = crate::bytes::decode(&output.stdout);
            text.push_str(&crate::bytes::decode(&output.stderr));
            if output.status.success() {
                Ok(text)
            } else {
                log.error(&format!("Error executing: {command}"));
                Err(text)
            }
        }
        Err(_) => {
            log.error(&format!("Error executing: {command}"));
            Err(String::new())
        }
    }
}

/// `PackageFiles`.
pub(super) fn package_files(
    generator: &mut Generator,
    interp: &mut Interp,
    log: &mut Logger,
) -> bool {
    let toplevel = generator.toplevel.clone();
    if !generator.wants_components(interp) {
        let output = generator
            .package_file_names
            .first()
            .cloned()
            .unwrap_or_default();
        return create_dmg(generator, interp, log, &toplevel, &output);
    }
    let mut package_files: Vec<(String, String)> = generator
        .components
        .keys()
        .map(|component| {
            let file = component_install_suffix(generator, interp, component);
            let dir = super::sanitize_name(&file, false);
            (file, dir)
        })
        .collect();
    package_files.sort();
    package_files.dedup();
    generator.package_file_names.clear();
    let extension = ".dmg";
    for (file, dir) in package_files {
        let name = if file == "ALL_IN_ONE" {
            option(interp, "CPACK_PACKAGE_FILE_NAME").unwrap_or_default()
        } else {
            file
        };
        let full = format!("{toplevel}/{name}{extension}");
        generator.package_file_names.push(full.clone());
        let source = format!("{toplevel}/{dir}");
        if !create_dmg(generator, interp, log, &source, &full) {
            return false;
        }
    }
    true
}

fn copy_file(source: &str, target: &str, log: &mut Logger) -> bool {
    if let Some(parent) = Path::new(target).parent() {
        let _ = fs::create_dir_all(parent);
    }
    if fs::copy(source, target).is_err() {
        log.error(&format!("Error copying {source} to {target}"));
        return false;
    }
    true
}

/// `CreateDMG`.
fn create_dmg(
    generator: &Generator,
    interp: &Interp,
    log: &mut Logger,
    src_dir: &str,
    output_file: &str,
) -> bool {
    let get = |name: &str| option(interp, name).unwrap_or_default();
    let icon = get("CPACK_PACKAGE_ICON");
    let volume_name =
        option(interp, "CPACK_DMG_VOLUME_NAME").unwrap_or_else(|| get("CPACK_PACKAGE_FILE_NAME"));
    let format = option(interp, "CPACK_DMG_FORMAT").unwrap_or_else(|| "UDZO".to_owned());
    let filesystem = option(interp, "CPACK_DMG_FILESYSTEM").unwrap_or_else(|| "HFS+".to_owned());
    let mut license_file = if is_on(interp, "CPACK_DMG_SLA_USE_RESOURCE_FILE_LICENSE") {
        get("CPACK_RESOURCE_FILE_LICENSE")
    } else {
        String::new()
    };
    let background = get("CPACK_DMG_BACKGROUND_IMAGE");
    let ds_store = get("CPACK_DMG_DS_STORE");
    let languages = get("CPACK_DMG_SLA_LANGUAGES");
    let setup_script = get("CPACK_DMG_DS_STORE_SETUP_SCRIPT");
    let disable_link = is_on(interp, "CPACK_DMG_DISABLE_APPLICATIONS_SYMLINK");
    let hdiutil = get("CPACK_COMMAND_HDIUTIL");

    // Only put a license on the image if the user provided one.
    if license_file.contains("CPack.GenericLicense.txt") {
        license_file.clear();
    }
    // Use the SLA directory if both it and a license file are set.
    if !license_file.is_empty() && !generator.sla_directory.is_empty() && !generator.single_license
    {
        license_file.clear();
    }

    let staging = src_dir.to_owned();
    if !disable_link {
        let _ = std::os::unix::fs::symlink("/Applications", format!("{staging}/Applications"));
    }
    if !icon.is_empty() && !copy_file(&icon, &format!("{staging}/.VolumeIcon.icns"), log) {
        log.error("Error copying disk volume icon.  Check the value of CPACK_PACKAGE_ICON.");
        return false;
    }
    if !ds_store.is_empty() && !copy_file(&ds_store, &format!("{staging}/.DS_Store"), log) {
        log.error(
            "Error copying disk volume settings file.  Check the value of CPACK_DMG_DS_STORE.",
        );
        return false;
    }
    if !background.is_empty() {
        let extension = crate::util::filename_last_extension(&background);
        if !copy_file(
            &background,
            &format!("{staging}/.background/background{extension}"),
            log,
        ) {
            log.error("Error copying disk volume background image.  Check the value of CPACK_DMG_BACKGROUND_IMAGE.");
            return false;
        }
    }

    let remount = !icon.is_empty() || !setup_script.is_empty();
    let mut temp_format = "UDZO";
    // A 1 MB padding file leaves room for changes to a remounted image.
    if remount {
        let padding = format!("{staging}/.dummy-padding-file");
        let created = fs::File::create(&padding).and_then(|file| file.set_len(1_048_576));
        if created.is_err() {
            log.error("Error creating dummy padding file.");
            return false;
        }
        temp_format = "UDRW";
    }

    let temp_image = format!("{}/temp.dmg", get("CPACK_TOPLEVEL_DIRECTORY"));
    let create = format!(
        "{hdiutil} create -ov -srcfolder \"{staging}\" -volname \"{volume_name}\" -fs \"{filesystem}\" -format {temp_format} \"{temp_image}\""
    );
    if let Err(error) = run_command(&create, log) {
        log.error(&format!("Error generating temporary disk image.\n{error}"));
        return false;
    }

    if remount {
        let mut had_error = false;
        let attach = format!("{hdiutil} attach \"{temp_image}\"");
        let Ok(attach_output) = run_command(&attach, log) else {
            log.error("Error attaching temporary disk image.");
            return false;
        };
        let mount = regex::Regex::new("(?s).*(/Volumes/[^\n]+)\n.*")
            .ok()
            .and_then(|regex| regex.captures(&attach_output))
            .and_then(|captures| captures.get(1))
            .map(|found| found.as_str().to_owned())
            .unwrap_or_default();
        let mount_name = mount.strip_prefix("/Volumes/").unwrap_or(&mount).to_owned();
        if fs::remove_file(format!("{mount}/.dummy-padding-file")).is_err() {
            log.error("Error removing dummy padding file.");
            had_error = true;
        }
        if !had_error && !icon.is_empty() {
            let setfile = format!("{} -a C \"{mount}\"", get("CPACK_COMMAND_SETFILE"));
            if let Err(error) = run_command(&setfile, log) {
                log.error(&format!(
                    "Error assigning custom icon to temporary disk image.\n{error}"
                ));
                had_error = true;
            }
        }
        if !had_error && !setup_script.is_empty() {
            let script = format!("osascript \"{setup_script}\" \"{mount_name}\"");
            if let Err(error) = run_command(&script, log) {
                log.error(&format!(
                    "Error executing custom script on disk image.\n{error}"
                ));
                had_error = true;
            }
        }
        let detach = format!("{hdiutil} detach \"{mount}\"");
        if run_command(&detach, log).is_err() {
            log.error("Error detaching temporary disk image.");
            return false;
        }
        if had_error {
            return false;
        }
    }

    let convert = format!(
        "{hdiutil} convert \"{temp_image}\" -format {format} -imagekey zlib-level=9 -o \"{output_file}\""
    );
    if let Err(error) = run_command(&convert, log) {
        log.error(&format!("Error compressing disk image.\n{error}"));
        return false;
    }

    if license_file.is_empty() && generator.sla_directory.is_empty() {
        return true;
    }
    // The old hard-coded style without an SLA directory.
    let old_style = generator.sla_directory.is_empty();
    let sla_xml = format!("{}/sla.xml", get("CPACK_TOPLEVEL_DIRECTORY"));
    let languages = if old_style {
        Vec::new()
    } else {
        crate::util::expand_list(&languages, false)
    };
    let header: Vec<u16> = if old_style {
        DEFAULT_LPIC.to_vec()
    } else {
        let mut header = vec![0, languages.len() as u16];
        for (index, language) in languages.iter().enumerate() {
            match region_code(language) {
                Ok(region) => {
                    header.push(region);
                    header.push(index as u16);
                    header.push(0);
                }
                Err(message) => {
                    log.error(&message);
                    return false;
                }
            }
        }
        header
    };
    let mut rez = RezDoc {
        lpic: RezArray {
            key: "LPic",
            entries: Vec::new(),
        },
        menu: RezArray {
            key: "STR#",
            entries: Vec::new(),
        },
        text: RezArray {
            key: "TEXT",
            entries: Vec::new(),
        },
        rtf: RezArray {
            key: "RTF ",
            entries: Vec::new(),
        },
    };
    // The LPic header is big-endian.
    rez.lpic.entries.push(RezDict {
        name: String::new(),
        id: 5000,
        data: header
            .iter()
            .flat_map(|value| value.to_be_bytes())
            .collect(),
    });
    let result = if old_style {
        write_license(generator, &mut rez, 0, "", &license_file)
    } else {
        languages
            .iter()
            .enumerate()
            .try_for_each(|(index, language)| {
                let file = if generator.single_license {
                    license_file.as_str()
                } else {
                    ""
                };
                write_license(generator, &mut rez, index + 5000, language, file)
            })
    };
    if let Err(error) = result {
        log.error(&format!("Error writing license file to SLA.\n{error}"));
        return false;
    }
    if fs::write(&sla_xml, rez_xml(&rez)).is_err() {
        log.error(&format!("Cannot write {sla_xml}"));
        return false;
    }
    let embed = format!(
        "{hdiutil} udifrez -xml \"{sla_xml}\" FIXME_WHY_IS_THIS_ARGUMENT_NEEDED \"{output_file}\""
    );
    if let Err(error) = run_command(&embed, log) {
        log.error(&format!("Error compressing disk image.\n{error}"));
        return false;
    }
    true
}

/// `WriteLicense`.
fn write_license(
    generator: &Generator,
    rez: &mut RezDoc,
    mut number: usize,
    language: &str,
    license_file: &str,
) -> Result<(), String> {
    let mut language = language.to_owned();
    if !license_file.is_empty() && !generator.single_license {
        number = 5002;
        language = "English".to_owned();
    }
    let mut rtf = false;
    let actual = if license_file.is_empty() {
        let base = format!("{}/{language}.license", generator.sla_directory);
        if Path::new(&format!("{base}.txt")).exists() {
            format!("{base}.txt")
        } else {
            rtf = true;
            format!("{base}.rtf")
        }
    } else {
        rtf = license_file.ends_with(".rtf");
        license_file.to_owned()
    };
    // License body: CR newlines.
    let mut data = Vec::new();
    for line in read_lines(&actual)? {
        data.extend_from_slice(&crate::bytes::encode(&line));
        data.push(b'\r');
    }
    data.push(b'\r');
    let license = RezDict {
        name: language.clone(),
        id: number,
        data,
    };
    if rtf {
        rez.rtf.entries.push(license);
    } else {
        rez.text.entries.push(license);
    }
    // Menu body: a big-endian line count, then length-prefixed lines.
    let lines: Vec<String> = if !license_file.is_empty() && !generator.single_license {
        DEFAULT_MENU.iter().map(|line| (*line).to_owned()).collect()
    } else {
        read_lines(&format!("{}/{language}.menu.txt", generator.sla_directory))?
    };
    let mut data = (lines.len() as u16).to_be_bytes().to_vec();
    for line in &lines {
        let bytes = crate::bytes::encode(line);
        data.push(bytes.len() as u8);
        data.extend_from_slice(&bytes);
    }
    rez.menu.entries.push(RezDict {
        name: language,
        id: number,
        data,
    });
    Ok(())
}

/// `ReadFile` with `BreakLongLine`: lines of at most 255 bytes, broken at
/// spaces.
fn read_lines(file: &str) -> Result<Vec<String>, String> {
    let content = fs::read(file).unwrap_or_default();
    let text = crate::bytes::decode(&content);
    let mut lines = Vec::new();
    let mut source: Vec<&str> = text.split('\n').collect();
    if text.ends_with('\n') {
        source.pop();
    }
    for line in source {
        let bytes = line.as_bytes();
        let mut start = 0;
        while start < bytes.len() {
            let mut length = 255;
            if start + length > bytes.len() {
                length = bytes.len() - start;
            } else {
                while length > 0 && bytes[start + length - 1] != b' ' {
                    length -= 1;
                }
            }
            if length == 0 {
                return Err("Please make sure there are no words (or character sequences not broken up by spaces or newlines) in your license file which are more than 255 characters long.".to_owned());
            }
            lines.push(String::from_utf8_lossy(&bytes[start..start + length]).into_owned());
            start += length;
        }
    }
    Ok(lines)
}

/// `WriteRezXML`.
fn rez_xml(rez: &RezDoc) -> String {
    use crate::generator::extra::xml::XmlWriter;
    let mut x = XmlWriter::new();
    x.start_document("UTF-8");
    x.start_element("plist");
    x.attribute("version", "1.0");
    x.start_element("dict");
    for array in [&rez.lpic, &rez.menu, &rez.text, &rez.rtf] {
        if array.entries.is_empty() {
            continue;
        }
        x.start_element("key");
        x.content(array.key);
        x.end_element();
        x.start_element("array");
        for dict in &array.entries {
            x.start_element("dict");
            for (key, element, value) in [
                ("Attributes", "string", "0x0000".to_owned()),
                ("Data", "data", base64(&dict.data)),
                ("ID", "string", dict.id.to_string()),
                ("Name", "string", dict.name.clone()),
            ] {
                x.start_element("key");
                x.content(key);
                x.end_element();
                x.start_element(element);
                x.content(&value);
                x.end_element();
            }
            x.end_element();
        }
        x.end_element();
    }
    x.end_element();
    x.end_element();
    x.end_document();
    x.out
}

/// `cmsysBase64_Encode` without an end mark.
fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::new();
    for chunk in data.chunks(3) {
        let a = u32::from(chunk[0]);
        let b = u32::from(*chunk.get(1).unwrap_or(&0));
        let c = u32::from(*chunk.get(2).unwrap_or(&0));
        let value = (a << 16) | (b << 8) | c;
        output.push(ALPHABET[(value >> 18) as usize & 63] as char);
        output.push(ALPHABET[(value >> 12) as usize & 63] as char);
        output.push(if chunk.len() > 1 {
            ALPHABET[(value >> 6) as usize & 63] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            ALPHABET[value as usize & 63] as char
        } else {
            '='
        });
    }
    output
}

/// The Script Manager region code of a language
/// (`CFLocaleCreateCanonicalLanguageIdentifierFromString` and
/// `LocaleStringToLangAndRegionCodes`).
#[cfg(target_os = "macos")]
fn region_code(language: &str) -> Result<u16, String> {
    use std::ffi::{CString, c_char, c_void};
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            text: *const c_char,
            encoding: u32,
        ) -> *const c_void;
        fn CFLocaleCreateCanonicalLanguageIdentifierFromString(
            alloc: *const c_void,
            identifier: *const c_void,
        ) -> *const c_void;
        fn CFStringGetCString(
            text: *const c_void,
            buffer: *mut c_char,
            size: isize,
            encoding: u32,
        ) -> u8;
        fn CFRelease(object: *const c_void);
    }
    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn LocaleStringToLangAndRegionCodes(
            locale: *const c_char,
            language: *mut i16,
            region: *mut i16,
        ) -> i32;
    }
    const UTF8: u32 = 0x0800_0100;
    const MAC_ROMAN: u32 = 0;
    let text =
        CString::new(language).map_err(|_| format!("{language} is not a recognized language"))?;
    let mut buffer = [0 as c_char; 65];
    // SAFETY: CoreFoundation calls with valid C strings and a buffer of the
    // size given; every created object is released.
    let (iso, err, region) = unsafe {
        let cf_language = CFStringCreateWithCString(std::ptr::null(), text.as_ptr(), UTF8);
        let iso =
            CFLocaleCreateCanonicalLanguageIdentifierFromString(std::ptr::null(), cf_language);
        CFRelease(cf_language);
        if iso.is_null() {
            return Err(format!("{language} is not a recognized language"));
        }
        CFStringGetCString(
            iso,
            buffer.as_mut_ptr(),
            (buffer.len() - 1) as isize,
            MAC_ROMAN,
        );
        CFRelease(iso);
        let mut lang = 0i16;
        let mut region = 0i16;
        let err = LocaleStringToLangAndRegionCodes(buffer.as_ptr(), &mut lang, &mut region);
        (
            std::ffi::CStr::from_ptr(buffer.as_ptr())
                .to_string_lossy()
                .into_owned(),
            err,
            region,
        )
    };
    if err != 0 {
        return Err(format!("No language/region code available for {iso}"));
    }
    Ok(region as u16)
}

#[cfg(not(target_os = "macos"))]
fn region_code(language: &str) -> Result<u16, String> {
    Err(format!("{language} is not a recognized language"))
}

/// `cmCPackBundleGenerator::InitializeInternal`.
pub(super) fn initialize_bundle(
    generator: &mut Generator,
    interp: &mut Interp,
    log: &mut Logger,
) -> bool {
    if option(interp, "CPACK_BUNDLE_NAME").is_none() {
        log.error("CPACK_BUNDLE_NAME must be set to use the Bundle generator.");
        return false;
    }
    if option(interp, "CPACK_BUNDLE_APPLE_CERT_APP").is_some() {
        let Some(codesign) = find_program("codesign", &[]) else {
            log.error("Cannot locate codesign command");
            return false;
        };
        set_if_not_set(interp, "CPACK_COMMAND_CODESIGN", &codesign);
    }
    initialize(generator, interp, log)
}

/// `cmCPackBundleGenerator::GetPackagingInstallPrefix`.
pub(super) fn bundle_install_prefix(interp: &Interp) -> String {
    format!(
        "/{}.app/Contents/Resources",
        option(interp, "CPACK_BUNDLE_NAME").unwrap_or_default()
    )
}

/// `cmCPackBundleGenerator::PackageFiles`.
pub(super) fn package_bundle(
    generator: &mut Generator,
    interp: &mut Interp,
    log: &mut Logger,
) -> bool {
    let toplevel = generator.toplevel.clone();
    if !construct_bundle(interp, log, &toplevel) || !sign_bundle(interp, log, &toplevel) {
        return false;
    }
    let output = generator
        .package_file_names
        .first()
        .cloned()
        .unwrap_or_default();
    create_dmg(generator, interp, log, &toplevel, &output)
}

/// `cmCPackBundleGenerator::ConstructBundle`.
fn construct_bundle(interp: &Interp, log: &mut Logger, staging: &str) -> bool {
    let get = |name: &str| option(interp, name).unwrap_or_default();
    let name = get("CPACK_BUNDLE_NAME");
    if name.is_empty() {
        log.error("CPACK_BUNDLE_NAME must be set.");
        return false;
    }
    let plist = get("CPACK_BUNDLE_PLIST");
    if plist.is_empty() {
        log.error("CPACK_BUNDLE_PLIST must be set.");
        return false;
    }
    let icon = get("CPACK_BUNDLE_ICON");
    if icon.is_empty() {
        log.error("CPACK_BUNDLE_ICON must be set.");
        return false;
    }
    let startup = get("CPACK_BUNDLE_STARTUP_COMMAND");
    let contents = format!("{staging}/{name}.app/Contents");
    if !copy_file(&plist, &format!("{contents}/Info.plist"), log) {
        log.error("Error copying plist.  Check the value of CPACK_BUNDLE_PLIST.");
        return false;
    }
    if !copy_file(&icon, &format!("{contents}/Resources/{name}.icns"), log) {
        log.error("Error copying bundle icon.  Check the value of CPACK_BUNDLE_ICON.");
        return false;
    }
    if !startup.is_empty() {
        let target = format!("{contents}/MacOS/{name}");
        if !copy_file(&startup, &target, log) {
            log.error(
                "Error copying startup command.  Check the value of CPACK_BUNDLE_STARTUP_COMMAND.",
            );
            return false;
        }
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&target, fs::Permissions::from_mode(0o777));
    }
    true
}

/// `cmCPackBundleGenerator::SignBundle`.
fn sign_bundle(interp: &Interp, log: &mut Logger, src_dir: &str) -> bool {
    let get = |name: &str| option(interp, name).unwrap_or_default();
    let cert = get("CPACK_BUNDLE_APPLE_CERT_APP");
    if cert.is_empty() {
        return true;
    }
    let codesign = get("CPACK_COMMAND_CODESIGN");
    let bundle = format!("{src_dir}/{}.app", get("CPACK_BUNDLE_NAME"));
    let parameter = option(interp, "CPACK_BUNDLE_APPLE_CODESIGN_PARAMETER")
        .unwrap_or_else(|| "--deep -f".to_owned());
    for file in crate::util::expand_list(&get("CPACK_BUNDLE_APPLE_CODESIGN_FILES"), false) {
        let command = format!(
            "{codesign} {parameter} -s \"{cert}\" -i {} \"{bundle}{file}\"",
            get("CPACK_APPLE_BUNDLE_ID")
        );
        if let Err(output) = run_command(&command, log) {
            log.error(&format!("Error signing file:{bundle}{file}\n{output}"));
            return false;
        }
    }
    let command = format!("{codesign} {parameter} -s \"{cert}\" \"{bundle}\"");
    if let Err(output) = run_command(&command, log) {
        log.error(&format!("Error signing the application binary.\n{output}"));
        return false;
    }
    let mut command = format!("{codesign} {parameter} -s \"{cert}\"");
    let entitlements = option(interp, "CPACK_BUNDLE_APPLE_ENTITLEMENTS");
    if let Some(entitlements) = &entitlements {
        command.push_str(&format!(" --entitlements {entitlements}"));
    }
    command.push_str(&format!(" \"{bundle}\""));
    if let Err(output) = run_command(&command, log) {
        log.error(&format!("Error signing the application package.\n{output}"));
        return false;
    }
    log.output("- Application has been codesigned");
    log.verbose(if entitlements.is_some() {
        "with entitlement sandboxing"
    } else {
        "without entitlement sandboxing"
    });
    true
}
