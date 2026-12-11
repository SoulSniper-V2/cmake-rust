//! Explain the usage requirements evaluated during generation. Only replay
//! the contributing interface, keeping the original consumer as the head.
use super::{ctx::GenCtx, genex_host::CtxHost};
use crate::genex;
use std::collections::BTreeSet;

pub(super) fn explain(ctx: &GenCtx<'_>, name: &str, needle: &str) -> Result<String, String> {
    let target = ctx
        .target(name)
        .ok_or_else(|| format!("unknown target {name}"))?;
    let key = ctx.target_key(target);
    let mut reports = BTreeSet::new();
    // Copy matching entries before replay: evaluating a generator expression
    // can itself populate the shared usage cache.
    let entries: Vec<_> = ctx
        .usage
        .borrow()
        .iter()
        .filter(|(memo, _)| memo.split('\0').next() == Some(&key))
        .map(|(memo, items)| (memo.clone(), items.clone()))
        .collect();
    for (memo, items) in entries {
        let mut fields = memo.split('\0').skip(1);
        let (Some(property), Some(config), Some(language)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if language.is_empty() {
            continue;
        }
        for item in items.iter() {
            let prefix = match property {
                "COMPILE_DEFINITIONS" => "-D",
                "COMPILE_OPTIONS" => "",
                "INCLUDE_DIRECTORIES" if item.system => "-isystem ",
                "INCLUDE_DIRECTORIES" => "-I",
                _ => continue,
            };
            let flag = format!("{prefix}{}", item.value);
            if needle != flag && needle != item.value {
                continue;
            }
            let mut path = vec![target.name.clone()];
            let mut origin = item.backtrace;
            if let Some(link) = &item.link_item {
                let mut host = CtxHost::new(ctx, target.makefile);
                let Some((chain, source)) = genex::usage_origin(
                    &mut host,
                    &key,
                    link,
                    property,
                    config,
                    language,
                    &item.value,
                )
                .map_err(|err| err.message)?
                else {
                    continue;
                };
                path.extend(chain);
                origin = Some(source);
            }
            let trace = ctx.backtrace(origin);
            let Some(frame) = trace.iter().rev().find(|frame| frame.line > 0) else {
                continue;
            };
            let config = if config.is_empty() {
                String::new()
            } else {
                format!(", {config}")
            };
            reports.insert(format!(
                "{flag} on {name} ({language}{config})\n  {}\n  {}:{} ({})",
                path.join(" -> "),
                frame.file,
                frame.line,
                frame.name.as_deref().unwrap_or(property)
            ));
        }
    }
    if reports.is_empty() {
        return Err(format!("no tracked compile flag {needle:?} on {name}"));
    }
    Ok(reports.into_iter().collect::<Vec<_>>().join("\n"))
}
