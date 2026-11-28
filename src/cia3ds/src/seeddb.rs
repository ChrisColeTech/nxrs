//! `seeddb.bin` parsing, seed lookup and the seed check word.
//!
//! The database is a flat sequence of 24-byte records: the program id (8 bytes,
//! little-endian) followed by the 16-byte seed. For a seed-crypto title the
//! NCCH header's seed check word equals the first big-endian u32 of
//! `SHA-256(seed || program_id)` with the program id in its stored
//! little-endian bytes.

use std::collections::BTreeMap;
use std::fmt;

use sha2::{Digest, Sha256};

/// One record: 8-byte program id + 16-byte seed.
pub const RECORD_LEN: usize = 24;

/// A typed `seeddb.bin` failure.
#[derive(Debug)]
pub enum SeedDbError {
    /// The file is not a whole number of 24-byte records.
    Truncated { len: usize },
    /// No record has this program id.
    MissingSeed { program_id: u64 },
    /// The record's seed does not produce the header's check word.
    SeedCheckMismatch {
        program_id: u64,
        computed: u32,
        header: u32,
    },
}

impl fmt::Display for SeedDbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { len } => write!(
                f,
                "seeddb.bin is {len} bytes, not a multiple of the 24-byte record size"
            ),
            Self::MissingSeed { program_id } => write!(
                f,
                "seeddb.bin has no seed for program id 0x{program_id:016X}"
            ),
            Self::SeedCheckMismatch {
                program_id,
                computed,
                header,
            } => write!(
                f,
                "the seed for program id 0x{program_id:016X} computes check word \
                 0x{computed:08X}, but the header stores 0x{header:08X}"
            ),
        }
    }
}

impl std::error::Error for SeedDbError {}

/// The parsed seed database, ordered by program id. `Debug` prints the record
/// count only, never a seed.
#[derive(Clone, Default)]
pub struct SeedDb {
    seeds: BTreeMap<u64, [u8; 16]>,
}

impl fmt::Debug for SeedDb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SeedDb")
            .field("records", &self.seeds.len())
            .finish_non_exhaustive()
    }
}

impl SeedDb {
    /// Parses a `seeddb.bin` image. An empty image is an empty database; a
    /// partial record is an error.
    pub fn parse(data: &[u8]) -> Result<Self, SeedDbError> {
        if !data.len().is_multiple_of(RECORD_LEN) {
            return Err(SeedDbError::Truncated { len: data.len() });
        }
        let mut seeds = BTreeMap::new();
        let (records, _) = data.as_chunks::<RECORD_LEN>();
        for record in records {
            let mut id_bytes = [0u8; 8];
            id_bytes.copy_from_slice(&record[..8]);
            let mut seed = [0u8; 16];
            seed.copy_from_slice(&record[8..]);
            seeds.insert(u64::from_le_bytes(id_bytes), seed);
        }
        Ok(Self { seeds })
    }

    /// The seed for `program_id`, if the database has one.
    pub fn get(&self, program_id: u64) -> Option<[u8; 16]> {
        self.seeds.get(&program_id).copied()
    }

    /// The seed for `program_id`, checked against the NCCH header's check word.
    pub fn verified_seed(
        &self,
        program_id: u64,
        header_check: u32,
    ) -> Result<[u8; 16], SeedDbError> {
        let seed = self
            .get(program_id)
            .ok_or(SeedDbError::MissingSeed { program_id })?;
        let computed = seed_check(&seed, program_id);
        if computed != header_check {
            return Err(SeedDbError::SeedCheckMismatch {
                program_id,
                computed,
                header: header_check,
            });
        }
        Ok(seed)
    }

    /// Number of records.
    pub fn len(&self) -> usize {
        self.seeds.len()
    }

    /// Whether the database has no records.
    pub fn is_empty(&self) -> bool {
        self.seeds.is_empty()
    }
}

/// The first big-endian u32 of `SHA-256(seed || program_id)`.
pub fn seed_check(seed: &[u8; 16], program_id: u64) -> u32 {
    let mut hasher = Sha256::new();
    hasher.update(seed);
    hasher.update(program_id.to_le_bytes());
    let digest = hasher.finalize();
    u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROGRAM_ID: u64 = 0x0004_0000_0017_5E00;

    fn record(program_id: u64, seed: [u8; 16]) -> Vec<u8> {
        let mut out = Vec::with_capacity(RECORD_LEN);
        out.extend_from_slice(&program_id.to_le_bytes());
        out.extend_from_slice(&seed);
        out
    }

    #[test]
    fn parses_and_looks_up_synthetic_records() {
        let mut data = record(PROGRAM_ID, [0x11u8; 16]);
        data.extend_from_slice(&record(0xABCD_EF01_2345_6789, [0x22u8; 16]));
        let db = SeedDb::parse(&data).expect("two whole records parse");
        assert_eq!(db.len(), 2);
        assert_eq!(db.get(PROGRAM_ID), Some([0x11u8; 16]));
        assert_eq!(db.get(0xABCD_EF01_2345_6789), Some([0x22u8; 16]));
        assert_eq!(db.get(0x1234), None);
    }

    #[test]
    fn seed_check_matches_precomputed_words() {
        assert_eq!(seed_check(&[0x11u8; 16], PROGRAM_ID), 0x2688_31E4);
        assert_eq!(
            seed_check(&[0x22u8; 16], 0xABCD_EF01_2345_6789),
            0xFD42_294B
        );
        println!(
            "seed check (synthetic seed, program id 0004000000175E00): 0x{:08X}",
            seed_check(&[0x11u8; 16], PROGRAM_ID)
        );
    }

    #[test]
    fn verified_seed_gates_on_the_header_word() {
        let db = SeedDb::parse(&record(PROGRAM_ID, [0x11u8; 16])).expect("record parses");
        assert_eq!(
            db.verified_seed(PROGRAM_ID, 0x2688_31E4)
                .expect("seed matches the header word"),
            [0x11u8; 16]
        );
        assert!(matches!(
            db.verified_seed(PROGRAM_ID, 0x0000_0000),
            Err(SeedDbError::SeedCheckMismatch {
                computed: 0x2688_31E4,
                ..
            })
        ));
        assert!(matches!(
            db.verified_seed(0x1234, 0),
            Err(SeedDbError::MissingSeed { program_id: 0x1234 })
        ));
    }

    #[test]
    fn rejects_a_partial_record_and_accepts_empty() {
        assert!(matches!(
            SeedDb::parse(&[0u8; 25]),
            Err(SeedDbError::Truncated { len: 25 })
        ));
        let empty = SeedDb::parse(&[]).expect("empty database parses");
        assert!(empty.is_empty());
    }
}
