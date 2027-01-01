//! Creates RAR archives with and without a password.
//!
//! The module has no compressor. It stores files, and encrypts the compressed data of the
//! fixtures. The formats of the headers are in <https://www.rarlab.com/technote.htm> and in
//! <https://github.com/markokr/rarfile>.

use std::fs;

use aes::{Aes128, Aes256};
use blake2s_simd::blake2sp::blake2sp;
use cbc::cipher::{BlockModeEncrypt as _, KeyIvInit as _, array::Array};
use hmac::{Hmac, KeyInit as _, Mac as _};
use sha2::{Digest as _, Sha256};

use crate::common::fixture;

const RAR4_SIGNATURE: &[u8] = b"Rar!\x1a\x07\x00";
const RAR5_SIGNATURE: &[u8] = b"Rar!\x1a\x07\x01\x00";

/// The salt and the first value of CBC in the archives of RAR 5.
const SALT: [u8; 16] = *b"0123456789abcdef";
const IV: [u8; 16] = *b"fedcba9876543210";
/// The padding of encrypted data. RAR uses random bytes.
const PADDING: u8 = 0xa5;

/// The password of the archives of RAR 4, and the key that belongs to it. The values come from
/// the tests of rarfile, so the module does not need its own calculation.
pub const RAR4_PASSWORD: &str = "pppppppppppppppppppppppppppp";
const RAR4_SALT: [u8; 8] = 0x1122_3344_5566_7788_u64.to_be_bytes();
const RAR4_KEY: [u8; 16] = 0xffff_33ff_af31_987c_899c_cc2f_965a_8927_u128.to_be_bytes();
const RAR4_IV: [u8; 16] = 0xbdff_6873_721b_247a_fa4f_9784_48a5_aeef_u128.to_be_bytes();

fn crc(bytes: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(bytes);
    crc.sum()
}

fn pad(data: &[u8]) -> Vec<u8> {
    let mut data = data.to_vec();
    data.resize(data.len().next_multiple_of(16), PADDING);
    data
}

fn hmac(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut hmac = Hmac::<Sha256>::new_from_slice(key).unwrap();
    hmac.update(data);
    hmac.finalize().into_bytes().into()
}

/// The encryption of an archive of RAR 5.
#[derive(Clone, Copy, Debug)]
pub struct Secret {
    pub password: &'static str,
    /// The number of rounds as a power of two.
    pub rounds: u8,
    /// Whether the archive contains bytes that prove the password.
    pub has_check: bool,
    /// Whether the key changes the checksums.
    pub changes_checksums: bool,
}

impl Secret {
    /// Returns the secret of most archives. The low number of rounds makes the tests fast.
    pub fn new(password: &'static str) -> Self {
        Self {
            password,
            rounds: 4,
            has_check: true,
            changes_checksums: true,
        }
    }

    /// Calculates PBKDF2 with more rounds than the archive declares.
    fn key(&self, more: u32) -> [u8; 32] {
        let mut last = hmac(
            self.password.as_bytes(),
            &[SALT.as_slice(), &[0, 0, 0, 1]].concat(),
        );
        let mut key = last;
        for _ in 1..(1 << self.rounds) + more {
            last = hmac(self.password.as_bytes(), &last);
            key.iter_mut()
                .zip(last)
                .for_each(|(sum, byte)| *sum ^= byte);
        }
        key
    }

    fn encrypt(&self, data: &[u8]) -> Vec<u8> {
        let mut data = pad(data);
        cbc::Encryptor::<Aes256>::new(&self.key(0).into(), &IV.into())
            .encrypt_blocks(Array::slice_as_chunks_mut(&mut data).0);
        data
    }

    /// Returns the fields of the encryption. `iv` is a part of them only for a file.
    fn fields(&self, flags: u8, iv: &[u8]) -> Vec<u8> {
        let mut fields = vec![0, flags | u8::from(self.has_check), self.rounds];
        fields.extend(SALT);
        fields.extend(iv);
        if self.has_check {
            let proof = self.key(32);
            let check: [u8; 8] =
                std::array::from_fn(|n| proof[n] ^ proof[n + 8] ^ proof[n + 16] ^ proof[n + 24]);
            fields.extend(check);
            fields.extend(&Sha256::digest(check)[..4]);
        }
        fields
    }
}

fn number(mut value: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    while value > 0x7f {
        bytes.push(value.to_le_bytes()[0] | 0x80);
        value >>= 7;
    }
    bytes.push(value.to_le_bytes()[0]);
    bytes
}

fn take_number(bytes: &mut &[u8]) -> u64 {
    let end = bytes.iter().position(|byte| byte & 0x80 == 0).unwrap();
    let number = bytes.split_off(..=end).unwrap();
    number
        .iter()
        .rev()
        .fold(0, |value, byte| (value << 7) | u64::from(byte & 0x7f))
}

/// Creates a header of RAR 5. A file has the size of its data even if it is empty.
pub fn header(
    kind: u64,
    flags: u64,
    fields: &[u8],
    records: &[u8],
    data_size: Option<usize>,
) -> Vec<u8> {
    let has_records = u64::from(!records.is_empty());
    let has_data = u64::from(data_size.is_some()) * 2;
    let mut header = [number(kind), number(flags | has_records | has_data)].concat();
    if has_records > 0 {
        header.extend(number(records.len() as u64));
    }
    header.extend(data_size.iter().flat_map(|size| number(*size as u64)));
    header.extend(fields);
    header.extend(records);
    let sized = [number(header.len() as u64), header].concat();
    [crc(&sized).to_le_bytes().as_slice(), &sized].concat()
}

/// Creates an additional record of a file of RAR 5.
pub fn record(kind: u64, fields: &[u8]) -> Vec<u8> {
    let record = [number(kind), fields.to_vec()].concat();
    [number(record.len() as u64), record].concat()
}

/// A file in an archive of RAR 5.
#[derive(Clone, Debug)]
pub struct File {
    /// The flags for a file that continues in another part.
    pub part_flags: u64,
    flags: u64,
    pub size: u64,
    pub attributes: u64,
    time: Vec<u8>,
    pub crc: Option<u32>,
    pub hash: Option<[u8; 32]>,
    /// The method, and the flag of a file that needs the earlier files.
    pub compression: u64,
    system: u64,
    pub name: String,
    pub records: Vec<u8>,
    /// The record with the encryption.
    pub encryption: Vec<u8>,
    pub data: Vec<u8>,
}

impl File {
    /// Creates a file without a compression.
    pub fn stored(name: &str, content: &[u8]) -> Self {
        Self {
            part_flags: 0,
            flags: 0,
            size: content.len() as u64,
            attributes: 0o100_644,
            time: Vec::new(),
            crc: Some(crc(content)),
            hash: None,
            compression: 0,
            system: 1,
            name: name.to_owned(),
            records: Vec::new(),
            encryption: Vec::new(),
            data: content.to_vec(),
        }
    }

    /// Creates a link without data. The type 1 is a symbolic link, 4 is another name of a file,
    /// and 5 is a copy of a file.
    pub fn link(name: &str, kind: u8, target: &[u8]) -> Self {
        let size = number(target.len() as u64);
        let mut file = Self::stored(name, b"");
        file.records = record(5, &[&[kind, 0], size.as_slice(), target].concat());
        file
    }

    /// Sets the time of the last change in seconds.
    pub fn with_time(mut self, time: u32) -> Self {
        self.flags |= 2;
        self.time = time.to_le_bytes().to_vec();
        self
    }

    /// Reads the files of an archive without a password.
    pub fn from_fixture(name: &str) -> Vec<Self> {
        let archive = fs::read(fixture(name)).unwrap();
        let mut rest = archive.strip_prefix(RAR5_SIGNATURE).unwrap();
        let mut files = Vec::new();
        while !rest.is_empty() {
            rest.split_off(..4).unwrap();
            let size = take_number(&mut rest);
            let mut fields = rest.split_off(..usize::try_from(size).unwrap()).unwrap();
            let kind = take_number(&mut fields);
            let flags = take_number(&mut fields);
            let mut optional = |flag| match flags & flag {
                0 => 0,
                _ => usize::try_from(take_number(&mut fields)).unwrap(),
            };
            let (records_size, data_size) = (optional(1), optional(2));
            let data = rest.split_off(..data_size).unwrap();
            if kind != 2 {
                continue;
            }
            let (mut fields, records) = fields.split_at(fields.len() - records_size);
            let flags = take_number(&mut fields);
            let size = take_number(&mut fields);
            let attributes = take_number(&mut fields);
            let time = fields.split_off(..if flags & 2 == 0 { 0 } else { 4 });
            let crc = (flags & 4 != 0)
                .then(|| u32::from_le_bytes(*fields.split_off(..4).unwrap().as_array().unwrap()));
            files.push(Self {
                part_flags: 0,
                flags: flags & !4,
                size,
                attributes,
                time: time.unwrap().to_vec(),
                crc,
                hash: None,
                compression: take_number(&mut fields),
                system: take_number(&mut fields),
                name: {
                    take_number(&mut fields);
                    String::from_utf8(fields.to_vec()).unwrap()
                },
                records: records.to_vec(),
                encryption: Vec::new(),
                data: data.to_vec(),
            });
        }
        files
    }

    /// Replaces the CRC with the hash BLAKE2sp.
    pub fn with_hash(mut self, content: &[u8]) -> Self {
        self.crc = None;
        self.hash = Some(*blake2sp(content).as_array());
        self
    }

    /// Encrypts the data, and changes the checksums if the secret needs it.
    pub fn encrypted(mut self, secret: &Secret) -> Self {
        self.data = secret.encrypt(&self.data);
        let mut flags = 0;
        if secret.changes_checksums {
            flags = 2;
            let key = secret.key(16);
            self.crc = self.crc.map(|crc| {
                let hash = hmac(&key, &crc.to_le_bytes());
                let words = hash.as_chunks().0.iter();
                words.fold(0, |sum, word| sum ^ u32::from_le_bytes(*word))
            });
            self.hash = self.hash.map(|hash| hmac(&key, &hash));
        }
        self.encryption = record(1, &secret.fields(flags, &IV));
        self
    }

    /// Splits the data into parts of a size. The checksum of each part except the last one is
    /// about its stored data, so it has nothing to do with the content.
    pub fn split(&self, size: usize) -> Vec<Self> {
        let count = self.data.len().div_ceil(size);
        let parts = self.data.chunks(size).enumerate();
        let parts = parts.map(|(index, data)| {
            let is_last = index + 1 == count;
            let mut part = self.clone();
            part.part_flags = (u64::from(index > 0) * 8) | (u64::from(!is_last) * 0x10);
            part.data = data.to_vec();
            if !is_last {
                part.crc = part.crc.map(|_| crc(data));
                part.hash = part.hash.map(|_| *blake2sp(data).as_array());
            }
            part
        });
        parts.collect()
    }

    pub fn header(&self) -> Vec<u8> {
        let flags = self.flags | (u64::from(self.crc.is_some()) * 4);
        let mut fields = [flags, self.size, self.attributes].map(number).concat();
        fields.extend(&self.time);
        fields.extend(self.crc.iter().flat_map(|crc| crc.to_le_bytes()));
        let name_size = self.name.len() as u64;
        fields.extend(
            [self.compression, self.system, name_size]
                .map(number)
                .concat(),
        );
        fields.extend(self.name.as_bytes());
        let hash = self
            .hash
            .map(|hash| record(2, &[&[0], hash.as_slice()].concat()));
        let records = [&self.encryption, &self.records, &hash.unwrap_or_default()];
        let records = records.map(Vec::as_slice).concat();
        header(2, self.part_flags, &fields, &records, Some(self.data.len()))
    }
}

/// Creates the parts of an archive of RAR 5. `names` encrypts all headers.
pub fn volumes(parts: &[Vec<File>], names: Option<&Secret>) -> Vec<Vec<u8>> {
    let is_solid = parts
        .iter()
        .flatten()
        .any(|file| file.compression & 0x40 != 0);
    let count = parts.len() as u64;
    let volume = |(index, files): (u64, &Vec<File>)| {
        let hide = |header: Vec<u8>| match names {
            Some(secret) => [IV.as_slice(), &secret.encrypt(&header)].concat(),
            None => header,
        };
        let mut archive = RAR5_SIGNATURE.to_vec();
        if let Some(secret) = names {
            archive.extend(header(4, 0, &secret.fields(0, &[]), &[], None));
        }
        let mut fields =
            vec![u8::from(count > 1) | u8::from(index > 0) << 1 | u8::from(is_solid) << 2];
        if index > 0 {
            fields.extend(number(index));
        }
        // The record has the position of a header that the archive does not contain.
        let locator = record(1, &[1, 0x80, 0x80, 1]);
        archive.extend(hide(header(1, 0, &fields, &locator, None)));
        for file in files {
            archive.extend(hide(file.header()));
            archive.extend(&file.data);
            // A service header with data.
            archive.extend(hide(header(
                3,
                0,
                &[0, 3, 0, 0, 1, 2, b'Q', b'O'],
                &[],
                Some(3),
            )));
            archive.extend(b"abc");
        }
        let has_next = u8::from(index + 1 < count);
        archive.extend(hide(header(5, 0, &[has_next], &[], None)));
        archive
    };
    (0..).zip(parts).map(volume).collect()
}

/// Creates an archive of RAR 5 with one part.
pub fn archive(files: &[File], names: Option<&Secret>) -> Vec<u8> {
    volumes(&[files.to_vec()], names).remove(0)
}

/// A block in an archive of RAR 4.
#[derive(Clone, Debug)]
pub struct Rar4Block {
    pub kind: u8,
    pub flags: u16,
    pub fields: Vec<u8>,
    pub data: Vec<u8>,
}

impl Rar4Block {
    pub fn from_fixture(name: &str) -> Vec<Self> {
        let archive = fs::read(fixture(name)).unwrap();
        let mut rest = archive.strip_prefix(RAR4_SIGNATURE).unwrap();
        let mut blocks = Vec::new();
        while let Some([_, _, kind, flags @ .., size_low, size_high]) = rest
            .split_off(..7)
            .map(|start| *start.as_array::<7>().unwrap())
        {
            let size = u16::from_le_bytes([size_low, size_high]);
            let fields = rest.split_off(..usize::from(size) - 7).unwrap();
            let data_size = match kind {
                0x74 => u32::from_le_bytes(*fields[..4].as_array().unwrap()),
                _ => 0,
            };
            blocks.push(Self {
                kind,
                flags: u16::from_le_bytes(flags),
                fields: fields.to_vec(),
                data: rest.split_off(..data_size as usize).unwrap().to_vec(),
            });
        }
        blocks
    }

    pub fn is_file(&self) -> bool {
        self.kind == 0x74
    }

    pub fn header(&self) -> Vec<u8> {
        let size = u16::try_from(self.fields.len() + 7).unwrap();
        let mut header = vec![self.kind];
        header.extend(self.flags.to_le_bytes());
        header.extend(size.to_le_bytes());
        header.extend(&self.fields);
        let [low, high, ..] = crc(&header).to_le_bytes();
        [&[low, high], header.as_slice()].concat()
    }

    /// Replaces the data of a file with a part of its encrypted data, and adds the salt.
    pub fn set_encrypted(&mut self, data: Vec<u8>) {
        /// The flags of an encrypted file, and of a file with a salt.
        const FLAGS: u16 = 0x404;
        self.flags |= FLAGS;
        self.fields[..4].copy_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
        // RAR 2.9 is the first version with this encryption.
        self.fields[17] = 29;
        let name_size = u16::from_le_bytes([self.fields[19], self.fields[20]]);
        let end = 25 + usize::from(name_size);
        self.fields.splice(end..end, RAR4_SALT);
        self.data = data;
    }
}

/// Encrypts data with [`RAR4_PASSWORD`].
pub fn encrypt_rar4(data: &[u8]) -> Vec<u8> {
    let mut data = pad(data);
    cbc::Encryptor::<Aes128>::new(&RAR4_KEY.into(), &RAR4_IV.into())
        .encrypt_blocks(Array::slice_as_chunks_mut(&mut data).0);
    data
}

/// Creates an archive of RAR 4. `hides_names` encrypts all headers after the first one.
pub fn rar4(blocks: &[Rar4Block], hides_names: bool) -> Vec<u8> {
    let mut archive = RAR4_SIGNATURE.to_vec();
    for block in blocks {
        let mut block = block.clone();
        if !hides_names {
            archive.extend(block.header());
        } else if block.kind == 0x73 {
            block.flags |= 0x80;
            archive.extend(block.header());
        } else {
            archive.extend(RAR4_SALT);
            archive.extend(encrypt_rar4(&block.header()));
        }
        archive.extend(&block.data);
    }
    archive
}
