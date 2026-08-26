//! Repository onboarding: identity, policy scaffolding, and baseline adoption.
//!
//! `init` never creates approval evidence. Adopting an existing repository is a
//! separate, explicit baseline signature.

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::extractor::presets::Preset;
use crate::policy::Policy;
use crate::store::RepoPaths;

/// What `init` found and created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitOutcome {
    /// The repository identity, newly created or already present.
    pub repository_id: String,
    /// Repository-relative path of the policy file.
    pub policy_path: String,
    /// Source roots written into the scaffolded policy.
    pub roots: Vec<String>,
    /// Extractors written into the scaffolded policy, by id.
    pub extractors: Vec<String>,
    /// Presets detected but not configured, with the reason, for the user to confirm.
    pub needs_confirmation: Vec<ConfirmationRequest>,
    /// Always false: `init` never produces approval evidence.
    pub created_approval: bool,
}

/// One thing `init` could not decide on its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmationRequest {
    /// The preset or source root in question.
    pub subject: String,
    /// Why it needs a human decision.
    pub reason: String,
    /// The action that resolves it, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remedy: Option<String>,
}

/// Options controlling repository initialization.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InitOptions {
    /// Explicit source roots; detected when empty.
    pub roots: Vec<String>,
    /// Explicit preset ids; detected when empty.
    pub presets: Vec<String>,
    /// Replace an existing configuration instead of refusing.
    pub force: bool,
}

/// Scaffold repository identity and extraction policy without creating approval.
pub fn init(paths: &RepoPaths, options: &InitOptions) -> Result<InitOutcome> {
    let _ = (paths, options);
    todo!("implemented by the CLI worker")
}

/// Detect plausible source roots for a repository, in stable order.
pub fn detect_roots(paths: &RepoPaths, presets: &[&'static Preset]) -> Result<Vec<String>> {
    let _ = (paths, presets);
    todo!("implemented by the CLI worker")
}

/// Load the repository policy, mapping absence to `NotInitialized`.
pub fn load_policy(paths: &RepoPaths) -> Result<Policy> {
    Policy::load(&paths.policy())
}
