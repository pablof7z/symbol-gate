//! `symbol-gate init`.

use symbol_gate_core::onboarding::{self, InitOptions};
use symbol_gate_core::store::RepoPaths;
use symbol_gate_core::{Error, ErrorCode, Result};

use crate::cli::InitArgs;
use crate::commands::{plural, Ctx};
use crate::json::Outcome;

/// Scaffold repository identity and extraction policy.
pub fn run(ctx: &Ctx, args: &InitArgs) -> Result<Outcome> {
    let root = match &args.root {
        Some(root) => root.clone(),
        None => std::env::current_dir()?,
    };
    let root = root.canonicalize().map_err(|e| Error::io(&root, e))?;
    if !root.is_dir() {
        return Err(Error::new(
            ErrorCode::InvalidArgument,
            format!("{} is not a directory", root.display()),
        ));
    }
    let paths = RepoPaths::new(root);

    ctx.progress(format!("initializing {}", paths.root.display()));
    let outcome = onboarding::init(
        &paths,
        &InitOptions {
            roots: args.source_root.clone(),
            presets: args.preset.clone(),
            force: args.force,
        },
    )?;

    let mut lines = vec![format!(
        "initialized {} ({})",
        outcome.repository_id, outcome.policy_path
    )];
    lines.push(format!("roots: {}", outcome.roots.join(", ")));
    lines.push(if outcome.extractors.is_empty() {
        "extractors: none".to_string()
    } else {
        format!("extractors: {}", outcome.extractors.join(", "))
    });
    if !outcome.needs_confirmation.is_empty() {
        lines.push(format!(
            "{} need confirmation:",
            plural(outcome.needs_confirmation.len(), "item", "items")
        ));
        for request in &outcome.needs_confirmation {
            lines.push(format!("  {}: {}", request.subject, request.reason));
            if let Some(remedy) = &request.remedy {
                lines.push(format!("    {remedy}"));
            }
        }
    }
    lines.push("no approval was created; run `scan`, then `serve` to review and sign in a browser".into());

    Outcome::lines(&outcome, lines)
}

