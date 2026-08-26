//! A signer for tests and demonstrations. Never for real approval.
//!
//! Implements the external-signer contract: reads an unsigned NIP-01 event as
//! JSON on stdin, writes the signed event to stdout. The key is derived from a
//! fixed seed given in `SYMBOL_GATE_TEST_SEED`, so it is reproducible and
//! entirely public — which is the point. A real signer holds a secret Symbol
//! Gate cannot read; this one holds a constant anyone can recompute.

use std::io::Read;

use k256::schnorr::SigningKey;
use symbol_gate_core::nostr::{serialize_for_id, Event, UnsignedEvent};

fn main() {
    let seed: u8 = std::env::var("SYMBOL_GATE_TEST_SEED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(7);
    let mut bytes = [seed; 32];
    bytes[0] = 0x01;
    let key = SigningKey::from_bytes(&bytes.into()).expect("valid scalar");

    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).expect("read stdin");
    let unsigned: UnsignedEvent = serde_json::from_slice(&input).expect("unsigned event JSON");

    let pubkey = hex::encode(key.verifying_key().to_bytes());
    let id = symbol_gate_core::canonical::sha256_hex(&serialize_for_id(
        &pubkey,
        unsigned.created_at,
        unsigned.kind,
        &unsigned.tags,
        &unsigned.content,
    ));
    let signature = key
        .sign_raw(&hex::decode(&id).expect("hex id"), &[0u8; 32])
        .expect("sign");

    let event = Event {
        id,
        pubkey,
        created_at: unsigned.created_at,
        kind: unsigned.kind,
        tags: unsigned.tags,
        content: unsigned.content,
        sig: hex::encode(signature.to_bytes()),
    };
    println!("{}", serde_json::to_string(&event).expect("serialize event"));
}
