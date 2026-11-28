//! 3DS CIA/NCCH parsing, crypto and a decrypt-on-read source, free of any
//! engine dependency.
//!
//! This crate is the encrypted-3DS read port (`docs/37-CIA-DECRYPT-PORT-PLAN.md`):
//!
//! - [`keys`]: [`KeyBag`], `aes_keys.txt`/boot9 parsing, the 128-bit key
//!   generator, and the ticket title-key (AES-CBC) decryption.
//! - [`crypto`]: AES-128 block, CTR (big-endian 128-bit counter) and CBC
//!   helpers.
//! - [`seeddb`]: `seeddb.bin` parsing, lookup and the seed check word.
//! - [`cia`]: the CIA header, 0x40-aligned sections, TMD content records and
//!   the ticket title key.
//! - [`ncch`]: the NCCH header/flags, region map, key selection, CTR counters
//!   and the ExeFS table.
//! - [`source`]: [`DecryptingSource`], a bounded positional reader over
//!   absolute dump offsets that decrypts NCCH regions on read and verifies the
//!   stored hashes.
//!
//! The built-in retail key set is compiled in as base64 (`builtin_keys.rs`)
//! and decoded by [`KeyBag::builtin`]; it is the only file in this crate that
//! carries key material. CIA-W2 owns the parsers and the source; CIA-W3 wires
//! the source into `translator3ds` and the CLI.

mod builtin_keys;

pub mod cia;
pub mod crypto;
pub mod keys;
pub mod ncch;
pub mod seeddb;
pub mod source;

pub use cia::{CiaError, CiaFormat, ContentRecord, Ticket};
pub use keys::{generate_key, KeyBag, KeyError, GENERATOR_CONSTANT};
pub use ncch::{CryptoMode, ExeFsEntry, KeyKind, Ncch, NcchError, Region};
pub use source::{DecryptingSource, SourceError, MAX_READ};
