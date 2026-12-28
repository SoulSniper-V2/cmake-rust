//! `cmCPackPropertiesGenerator`: writes INSTALL-scope properties for CPack.

use super::ctx::GenCtx;
use crate::util;

fn config_pattern(config: &str) -> String {
    let mut out = String::new();
    for ch in config.chars() {
        if ch.is_ascii_alphabetic() {
            out.push('[');
            out.push(ch.to_ascii_uppercase());
            out.push(ch.to_ascii_lowercase());
            out.push(']');
        } else {
            out.push(ch);
        }
    }
    out
}

/// `cmCPackPropertiesGenerator::GenerateScriptForConfig` for one file.
fn file_lines(
    ctx: &GenCtx,
    filename: &str,
    properties: &crate::props::Props,
    indent: &str,
) -> String {
    let mut out = String::new();
    let backtrace = Vec::new();
    let expanded_file = ctx
        .genex_eval(filename, 0, None, None, false, &backtrace)
        .value;
    let mut names: Vec<(&String, &String)> = properties.iter().collect();
    names.sort_by(|a, b| a.0.cmp(b.0));
    for (name, value) in names {
        let expanded_value = ctx
            .genex_eval(value, 0, None, None, false, &backtrace)
            .value;
        out.push_str(&format!(
            "{indent}set_property(INSTALL {} PROPERTY {} {})\n",
            util::escape_for_cmake(&expanded_file),
            util::escape_for_cmake(name),
            util::escape_for_cmake(&expanded_value),
        ));
    }
    out
}

/// `cmGlobalGenerator::GenerateCPackPropertiesFile`: one
/// `cmCPackPropertiesGenerator` per installed file, its actions per
/// configuration (`cmScriptGenerator::GenerateScriptActionsPerConfig`).
pub fn generate(ctx: &GenCtx) {
    let path = format!("{}/CPackProperties.cmake", ctx.interp.home_binary);
    if ctx.interp.ext.install_properties.is_empty() && !std::path::Path::new(&path).exists() {
        return;
    }
    let mut text = String::from("# CPack properties\n");
    let mut files: Vec<_> = ctx.interp.ext.install_properties.iter().collect();
    files.sort_by(|a, b| a.0.cmp(b.0));
    for (filename, properties) in files {
        if ctx.multi_config && !ctx.configs.is_empty() {
            for (index, config) in ctx.configs.iter().enumerate() {
                let keyword = if index == 0 { "if" } else { "elseif" };
                text.push_str(&format!(
                    "{keyword}(CPACK_BUILD_CONFIG MATCHES \"^({})$\")\n",
                    config_pattern(config)
                ));
                text.push_str(&file_lines(
                    &ctx.for_config(config),
                    filename,
                    properties,
                    "  ",
                ));
            }
            text.push_str("endif()\n");
        } else {
            text.push_str(&file_lines(ctx, filename, properties, ""));
        }
    }
    if let Err(error) = crate::platform::write_text(&path, text) {
        ctx.error(
            Vec::new(),
            format!("Could not write CPack properties file.\n{error}"),
        );
    }
}
