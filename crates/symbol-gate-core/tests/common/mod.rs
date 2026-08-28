//! Signing, for tests only.
//!
//! Production has no signer. A reviewer signs with a NIP-07 extension in the
//! browser, and the library only ever verifies what comes back, so a `Signer`
//! abstraction in the library would be an interface with one implementation and
//! that implementation would live here. Verification still has to be tested
//! against signatures that are actually valid, which is what this builds.
//!
//! The event shape is duplicated from `frontend/src/api/nostr.ts`, deliberately:
//! the browser is the real builder, and a test that reused a library helper
//! would be checking the library against itself rather than against the shape
//! the browser sends.

#![allow(dead_code)] // each test binary uses a subset

use k256::schnorr::SigningKey;

use symbol_gate_core::approval::POLICY_TAG;
use symbol_gate_core::nostr::{Event, UnsignedEvent};
use symbol_gate_core::workspace::Workspace;

/// Sign one unsigned event with `key`, exactly as an extension would.
pub fn sign_event(key: &SigningKey, unsigned: &UnsignedEvent) -> Event {
    let pubkey = hex::encode(key.verifying_key().to_bytes());
    let id = unsigned.id_for(&pubkey);
    let sig = key.sign_raw(&hex::decode(&id).expect("hex id"), &[0u8; 32]).expect("sign");
    Event {
        id,
        pubkey,
        created_at: unsigned.created_at,
        kind: unsigned.kind,
        tags: unsigned.tags.clone(),
        content: unsigned.content.clone(),
        sig: hex::encode(sig.to_bytes()),
    }
}

/// What one pass of [`sign_all`] wrote.
pub struct Signed {
    /// Declarations that had no covering signature before this pass.
    pub symbols: usize,
    /// Whether this pass signed the policy.
    pub policy: bool,
}

/// Sign and store every declaration no stored event already covers.
///
/// This is what the review application does across a reviewer's session,
/// collapsed into one call: signing only what is uncovered, so running it twice
/// is not running it twice.
pub fn sign_all(workspace: &Workspace, key: &SigningKey) -> Signed {
    let scan = workspace.scan().expect("scan");
    let store = workspace.approvals().expect("approvals");
    let policy_document = workspace.policy_document().expect("policy document");

    let mut policy = false;
    if !store.policy().iter().any(|stored| stored.event.content == policy_document) {
        let digest = workspace.policy().digest().expect("digest");
        let mut unsigned = UnsignedEvent::approval(&digest, &policy_document, 0);
        unsigned.tags = vec![vec![POLICY_TAG.to_string(), digest]];
        workspace.store_approval(&sign_event(key, &unsigned)).expect("stores policy");
        policy = true;
    }

    let mut symbols = 0usize;
    for entry in workspace.declarations(&scan) {
        let covered = store
            .for_symbol(&entry.symbol)
            .iter()
            .any(|stored| stored.event.content == entry.declaration);
        if covered {
            continue;
        }
        let unsigned = UnsignedEvent::approval(&entry.symbol, &entry.declaration, 0);
        workspace.store_approval(&sign_event(key, &unsigned)).expect("stores approval");
        symbols += 1;
    }

    Signed { symbols, policy }
}
