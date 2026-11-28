//! AES-128 primitives for the 3DS crypto: single blocks, CTR with a
//! big-endian 128-bit counter, and CBC.
//!
//! CTR is its own inverse, so [`ctr_xor`] serves decryption and encryption; the
//! counter is incremented as a big-endian 128-bit value (the 3DS convention).
//! Data lengths need not be block-aligned: the final partial block consumes
//! only the leading bytes of its keystream block.

use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes::Aes128;
use core::fmt;

/// An AES operation that cannot be performed on the given input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CryptoError {
    /// CBC needs whole 16-byte blocks.
    NotBlockAligned { len: usize },
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotBlockAligned { len } => write!(
                f,
                "the AES-CBC input is {len} bytes, not a multiple of the 16-byte block size"
            ),
        }
    }
}

impl std::error::Error for CryptoError {}

fn cipher(key: &[u8; 16]) -> Aes128 {
    Aes128::new(GenericArray::from_slice(key))
}

/// Encrypts one 16-byte block with AES-128.
pub fn encrypt_block(key: &[u8; 16], block: &[u8; 16]) -> [u8; 16] {
    let mut out = GenericArray::clone_from_slice(block);
    cipher(key).encrypt_block(&mut out);
    out.into()
}

/// Decrypts one 16-byte block with AES-128.
pub fn decrypt_block(key: &[u8; 16], block: &[u8; 16]) -> [u8; 16] {
    let mut out = GenericArray::clone_from_slice(block);
    cipher(key).decrypt_block(&mut out);
    out.into()
}

/// Adds one to a 16-byte big-endian counter, wrapping the 128-bit value.
pub fn increment_counter(counter: &mut [u8; 16]) {
    for byte in counter.iter_mut().rev() {
        let (next, carry) = byte.overflowing_add(1);
        *byte = next;
        if !carry {
            return;
        }
    }
}

/// XORs `data` in place with the AES-128-CTR keystream starting at `counter`.
///
/// Works for any length; `counter` is not advanced in the caller's copy.
pub fn ctr_xor(key: &[u8; 16], counter: &[u8; 16], data: &mut [u8]) {
    let cipher = cipher(key);
    let mut stream_counter = *counter;
    let mut keystream = GenericArray::clone_from_slice(&stream_counter);
    for (index, byte) in data.iter_mut().enumerate() {
        if index % 16 == 0 {
            keystream = GenericArray::clone_from_slice(&stream_counter);
            cipher.encrypt_block(&mut keystream);
            increment_counter(&mut stream_counter);
        }
        *byte ^= keystream[index % 16];
    }
}

/// Returns `data` XORed with the AES-128-CTR keystream (decryption, CTR being
/// its own inverse).
pub fn ctr_decrypt(key: &[u8; 16], counter: &[u8; 16], data: &[u8]) -> Vec<u8> {
    let mut out = data.to_vec();
    ctr_xor(key, counter, &mut out);
    out
}

/// AES-128-CBC decryption. `data` must be whole 16-byte blocks.
pub fn cbc_decrypt(key: &[u8; 16], iv: &[u8; 16], data: &[u8]) -> Result<Vec<u8>, CryptoError> {
    if !data.len().is_multiple_of(16) {
        return Err(CryptoError::NotBlockAligned { len: data.len() });
    }
    let cipher = cipher(key);
    let mut out = Vec::with_capacity(data.len());
    let mut previous = GenericArray::clone_from_slice(iv);
    let (blocks, _) = data.as_chunks::<16>();
    for chunk in blocks {
        let mut block = GenericArray::clone_from_slice(chunk);
        let cipher_block = block;
        cipher.decrypt_block(&mut block);
        for (byte, chain) in block.iter_mut().zip(previous.iter()) {
            *byte ^= chain;
        }
        previous = cipher_block;
        out.extend_from_slice(&block);
    }
    Ok(out)
}

/// AES-128-CBC encryption. `data` must be whole 16-byte blocks.
pub fn cbc_encrypt(key: &[u8; 16], iv: &[u8; 16], data: &[u8]) -> Result<Vec<u8>, CryptoError> {
    if !data.len().is_multiple_of(16) {
        return Err(CryptoError::NotBlockAligned { len: data.len() });
    }
    let cipher = cipher(key);
    let mut out = Vec::with_capacity(data.len());
    let mut previous = GenericArray::clone_from_slice(iv);
    let (blocks, _) = data.as_chunks::<16>();
    for chunk in blocks {
        let mut block = GenericArray::clone_from_slice(chunk);
        for (byte, chain) in block.iter_mut().zip(previous.iter()) {
            *byte ^= chain;
        }
        cipher.encrypt_block(&mut block);
        previous = block;
        out.extend_from_slice(&block);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex16(text: &str) -> [u8; 16] {
        let mut out = [0u8; 16];
        for (index, byte) in out.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16)
                .expect("test vector is hex");
        }
        out
    }

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len() / 2)
            .map(|index| {
                u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).expect("test vector is hex")
            })
            .collect()
    }

    fn to_hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    const NIST_KEY: &str = "2b7e151628aed2a6abf7158809cf4f3c";
    const NIST_CTR: &str = "f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff";
    const NIST_PLAINTEXT: &str = concat!(
        "6bc1bee22e409f96e93d7e117393172a",
        "ae2d8a571e03ac9c9eb76fac45af8e51",
        "30c81c46a35ce411e5fbc1191a0a52ef",
        "f69f2445df4f9b17ad2b417be66c3710"
    );
    const NIST_CTR_CIPHERTEXT: &str = concat!(
        "874d6191b620e3261bef6864990db6ce",
        "9806f66b7970fdff8617187bb9fffdff",
        "5ae4df3edbd5d35e5b4f09020db03eab",
        "1e031dda2fbe03d1792170a0f3009cee"
    );

    #[test]
    fn nist_ctr_single_block() {
        let key = hex16(NIST_KEY);
        let counter = hex16(NIST_CTR);
        let plaintext = hex(&NIST_PLAINTEXT[..32]);
        let ciphertext = ctr_decrypt(&key, &counter, &plaintext);
        assert_eq!(to_hex(&ciphertext), NIST_CTR_CIPHERTEXT[..32]);
        println!("NIST CTR single block: {}", to_hex(&ciphertext));
    }

    #[test]
    fn nist_ctr_multi_block() {
        let key = hex16(NIST_KEY);
        let counter = hex16(NIST_CTR);
        let plaintext = hex(NIST_PLAINTEXT);
        let ciphertext = ctr_decrypt(&key, &counter, &plaintext);
        assert_eq!(to_hex(&ciphertext), NIST_CTR_CIPHERTEXT);
        let round_trip = ctr_decrypt(&key, &counter, &ciphertext);
        assert_eq!(round_trip, plaintext);
        println!("NIST CTR four blocks: {}", to_hex(&ciphertext));
    }

    #[test]
    fn ctr_round_trip_unaligned() {
        let key = hex16("000102030405060708090a0b0c0d0e0f");
        let counter = hex16("0004000000175e000100000000000000");
        let plaintext = b"ctr works on any byte length, including a partial final block".to_vec();
        let odd = plaintext[..37].to_vec();
        assert_eq!(odd.len() % 16, 5);
        let ciphertext = ctr_decrypt(&key, &counter, &odd);
        assert_ne!(ciphertext, odd);
        let mut round_trip = ciphertext.clone();
        ctr_xor(&key, &counter, &mut round_trip);
        assert_eq!(round_trip, plaintext[..37]);
    }

    #[test]
    fn counter_increments_big_endian_and_wraps() {
        let mut counter = [0u8; 16];
        increment_counter(&mut counter);
        assert_eq!(counter[15], 1);
        assert_eq!(&counter[..15], &[0u8; 15]);

        let mut counter = [0xFFu8; 16];
        increment_counter(&mut counter);
        assert_eq!(counter, [0u8; 16]);

        let mut counter = [0u8; 16];
        counter[8..].copy_from_slice(&[0xFFu8; 8]);
        increment_counter(&mut counter);
        assert_eq!(&counter[..7], &[0u8; 7]);
        assert_eq!(counter[7], 1);
        assert_eq!(&counter[8..], &[0u8; 8]);
    }

    const NIST_CBC_IV: &str = "000102030405060708090a0b0c0d0e0f";
    const NIST_CBC_CIPHERTEXT: &str = concat!(
        "7649abac8119b246cee98e9b12e9197d",
        "5086cb9b507219ee95db113a917678b2",
        "73bed6b8e3c1743b7116e69e22229516",
        "3ff1caa1681fac09120eca307586e1a7"
    );

    #[test]
    fn nist_cbc_encrypts_and_decrypts() {
        let key = hex16(NIST_KEY);
        let iv = hex16(NIST_CBC_IV);
        let plaintext = hex(NIST_PLAINTEXT);
        let ciphertext = cbc_encrypt(&key, &iv, &plaintext).expect("aligned");
        assert_eq!(to_hex(&ciphertext), NIST_CBC_CIPHERTEXT);
        let round_trip = cbc_decrypt(&key, &iv, &ciphertext).expect("aligned");
        assert_eq!(round_trip, plaintext);
        println!("NIST CBC four blocks: {}", to_hex(&ciphertext));
    }

    #[test]
    fn cbc_rejects_unaligned_input() {
        let key = [0u8; 16];
        let iv = [0u8; 16];
        let error = cbc_decrypt(&key, &iv, &[0u8; 15]).expect_err("15 bytes must be refused");
        assert_eq!(error, CryptoError::NotBlockAligned { len: 15 });
        assert!(cbc_encrypt(&key, &iv, &[0u8; 17]).is_err());
    }
}
