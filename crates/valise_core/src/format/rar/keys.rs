//! Turns a password into the keys of an archive.
//!
//! The values come from the password, so this module has no type with the trait `Debug`. An
//! error also never contains them.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use aes::{Aes128, Aes256};
use cbc::cipher::{BlockModeDecrypt as _, KeyIvInit as _, array::Array};
use hmac::{Hmac, KeyInit as _, Mac as _};
use sha1::Sha1;
use sha2::{Digest as _, Sha256};

use crate::{Control, Error};

/// The size of an AES block in bytes.
pub(super) const BLOCK_SIZE: usize = 16;
/// The first value of CBC.
pub(super) type Iv = [u8; BLOCK_SIZE];

/// The longest password in UTF-16 units. RAR ignores the rest.
const LONGEST_PASSWORD: usize = 127;
/// The number of bytes in the salt of RAR 4, and in the salt of RAR 5.
pub(super) const RAR4_SALT_SIZE: usize = 8;
pub(super) const RAR5_SALT_SIZE: usize = 16;
/// The number of bytes that prove a password in RAR 5.
pub(super) const CHECK_SIZE: usize = 8;

/// The key of RAR 4 needs 16 steps. Each step supplies one byte of the first value of CBC.
const RAR4_STEPS: u32 = 16;
const RAR4_STEP_ROUNDS: u32 = 0x4000;
/// The size of a SHA-1 block in bytes, and the number of words in the schedule of a block.
const SHA1_BLOCK_SIZE: usize = 64;
const SHA1_SCHEDULE: usize = 80;

/// The largest number of rounds for RAR 5 as a power of two. RAR accepts the same number.
pub(super) const MAXIMUM_ROUNDS: u8 = 24;
/// The number of rounds after the key until the key for the checksums, and from there until
/// the value that proves the password.
const RAR5_NEXT_ROUNDS: u32 = 16;
/// The number of rounds between two tests for a cancellation.
const ROUNDS_PER_CHECK: u32 = 1024;

/// The values of an archive that lead to a key together with the password.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KeyParameters {
    Rar4 {
        salt: [u8; RAR4_SALT_SIZE],
    },
    Rar5 {
        salt: [u8; RAR5_SALT_SIZE],
        /// The number of rounds as a power of two.
        rounds: u8,
        /// The bytes that prove the password. An archive can omit them.
        check: Option<[u8; CHECK_SIZE]>,
    },
}

impl KeyParameters {
    /// Returns whether the archive contains the bytes that prove the password.
    pub fn has_check(&self) -> bool {
        matches!(self, Self::Rar5 { check: Some(_), .. })
    }
}

/// The keys of a password.
pub(super) struct Key {
    cipher: CipherKey,
    /// The first value of CBC. RAR 5 stores it in the archive instead.
    pub iv: Option<Iv>,
    /// The key that changes the checksums of RAR 5.
    hash_key: [u8; 32],
    check: [u8; CHECK_SIZE],
}

enum CipherKey {
    Aes128([u8; 16]),
    Aes256([u8; 32]),
}

/// Decrypts consecutive data.
pub(super) enum Decryptor {
    Aes128(cbc::Decryptor<Aes128>),
    Aes256(cbc::Decryptor<Aes256>),
}

impl Decryptor {
    /// Decrypts whole blocks.
    pub fn decrypt(&mut self, data: &mut [u8]) {
        let (blocks, rest) = Array::slice_as_chunks_mut(data);
        debug_assert!(rest.is_empty(), "the data has whole blocks");
        match self {
            Self::Aes128(decryptor) => decryptor.decrypt_blocks(blocks),
            Self::Aes256(decryptor) => decryptor.decrypt_blocks(blocks),
        }
    }
}

impl Key {
    /// Starts to decrypt data.
    pub fn decryptor(&self, iv: &Iv) -> Decryptor {
        match &self.cipher {
            CipherKey::Aes128(key) => Decryptor::Aes128(cbc::Decryptor::new(key.into(), iv.into())),
            CipherKey::Aes256(key) => Decryptor::Aes256(cbc::Decryptor::new(key.into(), iv.into())),
        }
    }

    /// Changes a checksum with the key, as RAR 5 does for an encrypted file. The result tells
    /// nothing about the content to a person without the password.
    pub fn change_crc(&self, crc: u32) -> u32 {
        let hash = hmac(&self.hash_key, &[&crc.to_le_bytes()]);
        let words = hash.as_chunks().0.iter().copied().map(u32::from_le_bytes);
        words.fold(0, |sum, word| sum ^ word)
    }

    /// Changes a BLAKE2sp hash in the same way as [`Self::change_crc`].
    pub fn change_hash(&self, hash: &[u8; 32]) -> [u8; 32] {
        hmac(&self.hash_key, &[hash])
    }

    fn rar4(password: &str, salt: &[u8], control: &Control) -> Result<Self, Error> {
        let mut seed: Vec<u8> = password
            .encode_utf16()
            .take(LONGEST_PASSWORD)
            .flat_map(u16::to_le_bytes)
            .chain(salt.iter().copied())
            .collect();
        let mut hash = Sha1::new();
        let mut length = 0;
        let mut iv = Iv::default();
        for (step, iv) in (0..RAR4_STEPS).zip(&mut iv) {
            control.check()?;
            for round in 0..RAR4_STEP_ROUNDS {
                let [low, middle, high, _] = (step * RAR4_STEP_ROUNDS + round).to_le_bytes();
                hash.update(&seed);
                hash.update([low, middle, high]);
                let free = SHA1_BLOCK_SIZE - length % SHA1_BLOCK_SIZE;
                length += seed.len() + 3;
                // RAR passes the seed to its own SHA-1. The function uses the memory of whole
                // blocks for its schedule, so these blocks of the seed change.
                if let Some(blocks) = seed.get_mut(free..) {
                    blocks
                        .as_chunks_mut()
                        .0
                        .iter_mut()
                        .for_each(replace_with_schedule);
                }
                if round == 0 {
                    *iv = *hash.clone().finalize().last().expect("a hash has bytes");
                }
            }
        }
        let mut key = [0; 16];
        for (key, hash) in key.chunks_mut(4).zip(hash.finalize().chunks(4)) {
            key.copy_from_slice(hash);
            key.reverse();
        }
        Ok(Self {
            cipher: CipherKey::Aes128(key),
            iv: Some(iv),
            hash_key: [0; 32],
            check: [0; CHECK_SIZE],
        })
    }

    fn rar5(password: &str, salt: &[u8], rounds: u8, control: &Control) -> Result<Self, Error> {
        let mut units = 0;
        let end = password
            .char_indices()
            .find(|(_, character)| {
                units += character.len_utf16();
                units > LONGEST_PASSWORD
            })
            .map_or(password.len(), |(end, _)| end);
        let password = &password.as_bytes()[..end];
        // PBKDF2 with HMAC-SHA256. The three results differ only in the number of rounds.
        let hmac = keyed_hmac(password);
        let mut last: [u8; 32] = finish(hmac.clone(), &[salt, &1_u32.to_be_bytes()]);
        let mut sum = last;
        let mut advance = |rounds: u32| {
            for round in 0..rounds {
                if round % ROUNDS_PER_CHECK == 0 {
                    control.check()?;
                }
                last = finish(hmac.clone(), &[&last]);
                for (sum, last) in sum.iter_mut().zip(last) {
                    *sum ^= last;
                }
            }
            Ok::<_, Error>(sum)
        };
        let key = advance((1 << rounds) - 1)?;
        let hash_key = advance(RAR5_NEXT_ROUNDS)?;
        let proof = advance(RAR5_NEXT_ROUNDS)?;
        let mut check = [0; CHECK_SIZE];
        for (index, byte) in proof.into_iter().enumerate() {
            check[index % CHECK_SIZE] ^= byte;
        }
        Ok(Self {
            cipher: CipherKey::Aes256(key),
            iv: None,
            hash_key,
            check,
        })
    }
}

/// Replaces a block with the last words of its SHA-1 schedule. SHA-1 reads the words in the
/// big-endian order. RAR leaves them in the order of the processor.
fn replace_with_schedule(block: &mut [u8; SHA1_BLOCK_SIZE]) {
    let mut words = [0_u32; SHA1_SCHEDULE];
    for (word, bytes) in words.iter_mut().zip(block.as_chunks().0) {
        *word = u32::from_be_bytes(*bytes);
    }
    for index in 16..SHA1_SCHEDULE {
        let sum = words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16];
        words[index] = sum.rotate_left(1);
    }
    let last = &words[SHA1_SCHEDULE - 16..];
    for (bytes, word) in block.as_chunks_mut().0.iter_mut().zip(last) {
        *bytes = word.to_le_bytes();
    }
}

fn keyed_hmac(key: &[u8]) -> Hmac<Sha256> {
    Hmac::new_from_slice(key).expect("HMAC accepts all sizes")
}

fn finish(mut hmac: Hmac<Sha256>, data: &[&[u8]]) -> [u8; 32] {
    for data in data {
        hmac.update(data);
    }
    hmac.finalize().into_bytes().into()
}

fn hmac(key: &[u8], data: &[&[u8]]) -> [u8; 32] {
    finish(keyed_hmac(key), data)
}

/// Returns whether the first bytes prove a password. RAR stores the start of their hash after
/// them, so damaged bytes do not reject the right password.
pub(super) fn is_intact_check(check: &[u8; CHECK_SIZE], hash: &[u8]) -> bool {
    Sha256::digest(check).starts_with(hash)
}

/// The salt, and the number of rounds as a power of two.
type KeyName = (Vec<u8>, u8);

/// The keys that an operation needs. The calculation of a key is slow on purpose, so each one
/// occurs once.
pub(super) struct Keys<'a> {
    password: Option<&'a str>,
    control: &'a Control,
    known: RefCell<HashMap<KeyName, Rc<Key>>>,
}

impl<'a> Keys<'a> {
    pub fn new(password: Option<&'a str>, control: &'a Control) -> Self {
        Self {
            password,
            control,
            known: RefCell::default(),
        }
    }

    /// Calculates the key. Returns also whether the archive proves that the password is right.
    ///
    /// The function fails if the password is missing, or if the archive proves that it is wrong.
    pub fn get(&self, parameters: &KeyParameters) -> Result<(Rc<Key>, bool), Error> {
        let password = self.password.ok_or(Error::PasswordRequired)?;
        let (salt, rounds, check) = match parameters {
            KeyParameters::Rar4 { salt } => (salt.as_slice(), 0, None),
            KeyParameters::Rar5 {
                salt,
                rounds,
                check,
            } => (salt.as_slice(), *rounds, *check),
        };
        // The two versions have salts of different sizes.
        let name = (salt.to_vec(), rounds);
        let known = self.known.borrow().get(&name).cloned();
        let key = match known {
            Some(key) => key,
            None => {
                let key = Rc::new(match parameters {
                    KeyParameters::Rar4 { .. } => Key::rar4(password, salt, self.control)?,
                    KeyParameters::Rar5 { .. } => Key::rar5(password, salt, rounds, self.control)?,
                });
                self.known.borrow_mut().insert(name, Rc::clone(&key));
                key
            }
        };
        match check {
            Some(check) if check != key.check => Err(Error::WrongPassword),
            check => Ok((key, check.is_some())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rar4(password: &str, salt: &[u8]) -> (String, String) {
        let key = Key::rar4(password, salt, &Control::default()).unwrap();
        let CipherKey::Aes128(bytes) = key.cipher else {
            panic!("RAR 4 uses AES-128");
        };
        (hex(&bytes), hex(&key.iv.unwrap()))
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// The expected values come from the tests of the project rarfile.
    #[test]
    fn derives_the_keys_of_rar_4() {
        let salt = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
        let expect = |(key, iv): (String, String), expected: [&str; 2]| {
            assert_eq!([key.as_str(), iv.as_str()], expected);
        };
        expect(
            rar4("password", &[0, 0xff, 0]),
            [
                "a160cb31cb262e9231c0b6fc984fbb0d",
                "aa54a659fb0c359b30f353a6343fb11d",
            ],
        );
        expect(
            rar4(&"p".repeat(28), &salt),
            [
                "ffff33ffaf31987c899ccc2f965a8927",
                "bdff6873721b247afa4f978448a5aeef",
            ],
        );
        // The seed has more than 64 bytes, so the schedule of SHA-1 changes it.
        expect(
            rar4(&"p".repeat(29), &salt),
            [
                "306cafde28f1ea78c9427c3ec642c0db",
                "173ecdf574c0bfe9e7c23bdfd96fa435",
            ],
        );
        for length in [127, 200] {
            expect(
                rar4(&"p".repeat(length), &salt),
                [
                    "b1bc223609af7d4f3b70e5a254ac2501",
                    "302c97945530d7ffa7c551eb2dd21a90",
                ],
            );
        }
    }

    /// The expected values come from `hashlib.pbkdf2_hmac` of Python with 2^10 rounds, and with
    /// 16 and 32 rounds more.
    #[test]
    fn derives_the_keys_of_rar_5() {
        let salt: Vec<u8> = (0..16).collect();
        let key = Key::rar5("пароль", &salt, 10, &Control::default()).unwrap();
        let CipherKey::Aes256(bytes) = key.cipher else {
            panic!("RAR 5 uses AES-256");
        };
        assert_eq!(
            hex(&bytes),
            "58edc8cea9307ed9468ff8bcb4d97fd455dd70b38447279f7f7c1c2e1349e96c"
        );
        assert_eq!(
            hex(&key.hash_key),
            "a6d57643a75494123faab0d9644abfc5cdbd370633dbef3e69e69980d8d15900"
        );
        assert_eq!(hex(&key.check), "77ec5080999c8a1e");
        assert_eq!(key.change_crc(0x1234_5678), 0x8322_1cac);
        assert_eq!(
            hex(&key.change_hash(&[7; 32])),
            "3dc478d2fc8f9eeb6385c92f0f3df81fd44124fa098b05fe4ae5a5dd3ee6b007"
        );

        // RAR ignores the end of a long password.
        let long = |length| {
            let key = Key::rar5(&"p".repeat(length), &salt, 0, &Control::default());
            key.unwrap().check
        };
        assert_eq!(long(127), long(128));
        assert_ne!(long(126), long(127));
    }

    #[test]
    fn a_cancellation_stops_the_calculation() {
        let control = Control::default();
        control.cancel();
        for parameters in [
            KeyParameters::Rar4 { salt: [1; 8] },
            KeyParameters::Rar5 {
                salt: [1; 16],
                rounds: MAXIMUM_ROUNDS,
                check: None,
            },
        ] {
            let result = Keys::new(Some("password"), &control).get(&parameters);
            assert!(matches!(result.map(|_| ()), Err(Error::Canceled)));
        }
    }
}
