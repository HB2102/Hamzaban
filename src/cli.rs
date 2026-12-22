//! Debug command line: `hamzaban --translate "text" [--provider id]`.
//!
//! Translates once using the normal config and prints the result and the provider used.
//! Handy for checking providers (including your own `custom`/`llm` entries) without the UI.

use std::io::Write;

#[cfg(windows)]
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};

use crate::{config, detect, secrets, translate};

pub fn run(args: &[String]) -> i32 {
    // The app uses the GUI subsystem, so borrow the console of the shell that started us.
    #[cfg(windows)]
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
    let mut out = std::io::stdout();
    let code = match translate_cmd(args) {
        Ok(text) => {
            let _ = writeln!(out, "\n{text}");
            0
        }
        Err(e) => {
            let _ = writeln!(out, "\nerror: {e}");
            1
        }
    };
    let _ = out.flush();
    code
}

fn translate_cmd(args: &[String]) -> Result<String, String> {
    let mut text = None;
    let mut provider = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--provider" => provider = Some(it.next().ok_or("--provider needs an id")?.clone()),
            _ if text.is_none() => text = Some(a.clone()),
            other => return Err(format!("unexpected argument \"{other}\"")),
        }
    }
    let text = text.ok_or("usage: --translate \"text\" [--provider id]")?;
    let text = text.trim();

    let mut cfg = if crate::paths::config_file().exists() {
        let loaded = config::load();
        if let Some(e) = loaded.error {
            println!("warning: {e}");
        }
        loaded.config
    } else {
        config::Config::default()
    };
    if let Some(p) = provider {
        cfg.disabled_providers.retain(|d| d != &p);
        cfg.chain = vec![p];
    }

    let source = detect::detect(text).ok_or("nothing to translate (no letters)")?;
    let target = detect::target_for(source);
    let secrets = secrets::Secrets::load();
    let (engine, warnings) = translate::build_engine(&cfg, &|id| config::resolve_key(&cfg, &secrets, id));
    for w in warnings {
        println!("warning: {w}");
    }

    let started = std::time::Instant::now();
    match engine.translate(text, source, target) {
        Ok(out) => {
            for (id, e) in &out.failures {
                println!("failed: {id}: {e}");
            }
            let detected = out.translation.detected.as_deref().unwrap_or(source.code);
            Ok(format!(
                "{} -> {} via {} ({}){} in {} ms\n{}",
                detected.to_ascii_uppercase(),
                target.label(),
                out.provider_name,
                out.provider_id,
                if out.from_cache { ", cached" } else { "" },
                started.elapsed().as_millis(),
                out.translation.text
            ))
        }
        Err(fail) => {
            for (id, e) in &fail.errors {
                println!("failed: {id}: {e}");
            }
            Err(fail.message.to_owned())
        }
    }
}
