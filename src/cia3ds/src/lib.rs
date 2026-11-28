//! 3DS CIA/NCCH crypto primitives, free of any engine dependency.
//!
//! This crate is the crypto core of the encrypted-3DS read port
//! (`docs/37-CIA-DECRYPT-PORT-PLAN.md`). It owns the key set and the
//! primitives the decrypting source is built on:
//!
//! - [`keys`]: [`KeyBag`], `aes_keys.txt`/boot9 parsing, the 128-bit key
//!   generator, and the ticket title-key (AES-CBC) decryption.
//! - [`crypto`]: AES-128 block, CTR (big-endian 128-bit counter) and CBC
//!   helpers.
//! - [`seeddb`]: `seeddb.bin` parsing, lookup and the seed check word.
//!
//! The built-in retail key set is compiled in as base64 (`builtin_keys.rs`)
//! and decoded by [`KeyBag::builtin`]; it is the only file in this crate that
//! carries key material. The consumers are CIA-W2 (`cia`/`ncch`/decrypt-on-read
//! source, in this crate later) and CIA-W3 (the `translator3ds`/CLI hooks);
//! nothing in W1 links this crate yet.

mod builtin_keys;

pub mod crypto;
pub mod keys;
pub mod seeddb;

pub use keys::{generate_key, KeyBag, KeyError, GENERATOR_CONSTANT};
