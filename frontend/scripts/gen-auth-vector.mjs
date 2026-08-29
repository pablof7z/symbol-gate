// Produce one NIP-98 event signed with the in-browser primitives, so a Rust
// test can prove the server verifies exactly what the browser signer emits.
import { schnorr } from "@noble/curves/secp256k1";
import { sha256 } from "@noble/hashes/sha256";
import { bytesToHex, hexToBytes, utf8ToBytes } from "@noble/hashes/utils";
import { bech32 } from "@scure/base";

// A fixed, throwaway secret so the fixture is stable across runs.
const secret = sha256(utf8ToBytes("symbol-gate cross-language test key"));
const nsec = bech32.encode("nsec", bech32.toWords(secret), 1000);
const pubkey = bytesToHex(schnorr.getPublicKey(secret));

const event = {
  created_at: 1700000000,
  kind: 27235,
  tags: [
    ["u", "https://sign.example/api/v1/auth"],
    ["method", "POST"],
  ],
  content: "",
};

const serialized = JSON.stringify([
  0,
  pubkey,
  event.created_at,
  event.kind,
  event.tags,
  event.content,
]);
const id = bytesToHex(sha256(utf8ToBytes(serialized)));
const sig = bytesToHex(schnorr.sign(hexToBytes(id), secret));

console.log(JSON.stringify({ nsec, pubkey, id, sig, ...event }, null, 2));
