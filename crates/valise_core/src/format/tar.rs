//! Reads and changes the headers of a tar archive.
//!
//! libarchive reads the content of the archives. It changes the form of Unicode names, and
//! cannot copy a header without a change, so this module works with the stored bytes.

use std::io::{self, Read};

/// The size of a block in bytes. Headers and data fill whole blocks.
pub const BLOCK_SIZE: usize = 512;
/// The largest data of an additional header in bytes. A larger one is a sign for damage.
const LONGEST_DATA: usize = 16 << 20;

/// The fields of a header as ranges of bytes.
pub const NAME: std::ops::Range<usize> = 0..100;
const SIZE: std::ops::Range<usize> = 124..136;
const MODIFIED: std::ops::Range<usize> = 136..148;
const CHECKSUM: std::ops::Range<usize> = 148..156;
const KIND: usize = 156;
pub const TARGET: std::ops::Range<usize> = 157..257;
const MAGIC: std::ops::Range<usize> = 257..265;
/// The first part of a long name.
const PREFIX: std::ops::Range<usize> = 345..500;
/// The program `star` stores two times after a shorter prefix, and marks the header.
const STAR_PREFIX: std::ops::Range<usize> = 345..476;
const STAR_MAGIC: std::ops::Range<usize> = 508..512;

/// The magic of the format POSIX ustar with its version. GNU tar writes another one, and has
/// no prefix.
const USTAR: &[u8] = b"ustar\x0000";

/// The types of the additional headers. They describe the next item, except for the last two,
/// which describe the archive.
const PAX: u8 = b'x';
const PAX_SOLARIS: u8 = b'X';
const ACCESS_LIST: u8 = b'A';
pub const LONG_NAME: u8 = b'L';
pub const LONG_TARGET: u8 = b'K';
const GLOBAL_PAX: u8 = b'g';
const VOLUME: u8 = b'V';

const FILE: u8 = b'0';
/// The name that GNU tar gives to a header with a long name.
const LONG_NAME_HEADER: &[u8] = b"././@LongLink";
/// The name of a new header with attributes. Only old programs show it.
const PAX_HEADER: &[u8] = b"PaxHeaders/attributes";

/// The keys of the attributes that this module changes.
pub const PATH: &[u8] = b"path";
pub const LINK_PATH: &[u8] = b"linkpath";
/// The name of a sparse file. The path then has no meaning.
pub const SPARSE_NAME: &[u8] = b"GNU.sparse.name";

pub type Block = [u8; BLOCK_SIZE];

/// An additional header with its data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extension {
    header: Block,
    data: Vec<u8>,
}

impl Extension {
    /// Creates a header that belongs to the item of `header`.
    fn new(kind: u8, name: &[u8], data: Vec<u8>, header: &Block) -> Self {
        let mut new = [0; BLOCK_SIZE];
        put(&mut new, NAME, name);
        put(&mut new, 100..108, b"0000644");
        put(&mut new, 108..116, b"0000000");
        put(&mut new, 116..124, b"0000000");
        new[MODIFIED].copy_from_slice(&header[MODIFIED]);
        new[KIND] = kind;
        put(&mut new, MAGIC, USTAR);
        let mut extension = Self {
            header: new,
            data: Vec::new(),
        };
        extension.set_data(data);
        extension
    }

    pub fn kind(&self) -> u8 {
        self.header[KIND]
    }

    fn is_pax(&self) -> bool {
        matches!(self.kind(), PAX | PAX_SOLARIS)
    }

    /// Returns whether the header describes the archive, and not only the next item.
    pub fn is_for_archive(&self) -> bool {
        matches!(self.kind(), GLOBAL_PAX | VOLUME)
    }

    fn set_data(&mut self, data: Vec<u8>) {
        put(
            &mut self.header,
            SIZE,
            format!("{:011o}", data.len()).as_bytes(),
        );
        set_checksum(&mut self.header);
        self.data = data;
    }

    pub fn write(&self, output: &mut Vec<u8>) {
        output.extend_from_slice(&self.header);
        output.extend_from_slice(&self.data);
        output.resize(output.len().next_multiple_of(BLOCK_SIZE), 0);
    }
}

/// The headers of an item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub extensions: Vec<Extension>,
    pub header: Block,
}

impl Member {
    /// Reads all headers of an item. The reader then stands at the start of the data.
    pub fn read(input: &mut impl Read) -> io::Result<Self> {
        let mut extensions = Vec::new();
        loop {
            let mut header = [0; BLOCK_SIZE];
            input.read_exact(&mut header)?;
            let is_extension = matches!(
                header[KIND],
                PAX | PAX_SOLARIS | ACCESS_LIST | LONG_NAME | LONG_TARGET | GLOBAL_PAX | VOLUME
            );
            if !is_extension {
                return Ok(Self { extensions, header });
            }
            let length = number(&header[SIZE])
                .filter(|length| *length <= LONGEST_DATA)
                .ok_or_else(invalid)?;
            let mut data = vec![0; length.next_multiple_of(BLOCK_SIZE)];
            input.read_exact(&mut data)?;
            data.truncate(length);
            extensions.push(Extension { header, data });
        }
    }

    /// Returns the last value of an attribute.
    pub fn attribute(&self, key: &[u8]) -> Option<&[u8]> {
        let extensions = self.extensions.iter().rev();
        extensions
            .filter(|extension| extension.is_pax())
            .find_map(|extension| {
                let attributes = attributes(&extension.data)?;
                let mut attributes = attributes.into_iter().rev();
                attributes.find_map(|attribute| (attribute.key == key).then_some(attribute.value))
            })
    }

    /// Returns the data of the last additional header with the type.
    fn long_text(&self, kind: u8) -> Option<&[u8]> {
        let mut extensions = self.extensions.iter().rev();
        let extension = extensions.find(|extension| extension.kind() == kind)?;
        Some(until_zero(&extension.data))
    }

    /// Returns the bytes of the name.
    pub fn name(&self) -> Vec<u8> {
        let long = self
            .attribute(SPARSE_NAME)
            .or_else(|| self.attribute(PATH))
            .or_else(|| self.long_text(LONG_NAME));
        if let Some(name) = long {
            return name.to_vec();
        }
        let name = until_zero(&self.header[NAME]);
        match self.prefix().map(|range| until_zero(&self.header[range])) {
            Some(prefix) if !prefix.is_empty() => [prefix, name].join(&b'/'),
            _ => name.to_vec(),
        }
    }

    /// Returns whether an attribute contains the name. The text of an attribute is UTF-8, also
    /// before a header of an older format.
    pub fn has_unicode_name(&self) -> bool {
        [SPARSE_NAME, PATH]
            .iter()
            .any(|key| self.attribute(key).is_some())
    }

    /// Returns whether an attribute contains the target of a link. See
    /// [`Self::has_unicode_name`].
    pub fn has_unicode_target(&self) -> bool {
        self.attribute(LINK_PATH).is_some()
    }

    /// Returns the bytes of the target of a link.
    pub fn target(&self) -> &[u8] {
        self.attribute(LINK_PATH)
            .or_else(|| self.long_text(LONG_TARGET))
            .unwrap_or_else(|| until_zero(&self.header[TARGET]))
    }

    /// Returns the place of the first part of a long name.
    fn prefix(&self) -> Option<std::ops::Range<usize>> {
        let is_ustar = self.header[MAGIC].starts_with(&USTAR[..6]);
        is_ustar.then(|| match &self.header[STAR_MAGIC] {
            b"tar\0" => STAR_PREFIX,
            _ => PREFIX,
        })
    }

    /// Gives the item another name. All other information stays. `is_unicode` tells whether
    /// the name is UTF-8, because the header itself does not declare an encoding.
    pub fn set_name(&mut self, name: &[u8], is_unicode: bool) -> io::Result<()> {
        let key = match self.attribute(SPARSE_NAME) {
            Some(_) => SPARSE_NAME,
            None => PATH,
        };
        self.set_text(name, is_unicode, key, LONG_NAME)?;
        if key == PATH {
            put(&mut self.header, NAME, shorten(name));
            if let Some(prefix) = self.prefix() {
                self.header[prefix].fill(0);
            }
            set_checksum(&mut self.header);
        }
        Ok(())
    }

    /// Gives the link another target. See [`Self::set_name`].
    pub fn set_target(&mut self, target: &[u8], is_unicode: bool) -> io::Result<()> {
        self.set_text(target, is_unicode, LINK_PATH, LONG_TARGET)?;
        put(&mut self.header, TARGET, shorten(target));
        set_checksum(&mut self.header);
        Ok(())
    }

    /// Changes a hard link with its own data to a file.
    pub fn make_file(&mut self) -> io::Result<()> {
        self.extensions
            .retain(|extension| extension.kind() != LONG_TARGET);
        self.set_attribute(LINK_PATH, None)?;
        self.header[KIND] = FILE;
        self.header[TARGET].fill(0);
        set_checksum(&mut self.header);
        Ok(())
    }

    /// Stores a text in the additional headers if the header has no place for it.
    fn set_text(&mut self, text: &[u8], is_unicode: bool, key: &[u8], long: u8) -> io::Result<()> {
        self.extensions.retain(|extension| extension.kind() != long);
        let fits = text.len() <= NAME.len();
        if is_unicode || key == SPARSE_NAME {
            let is_needed = !fits || !text.is_ascii() || self.attribute(key).is_some();
            return self.set_attribute(key, is_needed.then_some(text));
        }
        // The attributes must contain UTF-8.
        self.set_attribute(key, None)?;
        if !fits {
            let data = [text, b"\0"].concat();
            let extension = Extension::new(long, LONG_NAME_HEADER, data, &self.header);
            self.extensions.push(extension);
        }
        Ok(())
    }

    /// Changes or removes an attribute. The bytes of the other attributes stay.
    fn set_attribute(&mut self, key: &[u8], value: Option<&[u8]>) -> io::Result<()> {
        let mut new = value.map(|value| attribute(key, value));
        for extension in self.extensions.iter_mut().rev() {
            if !extension.is_pax() {
                continue;
            }
            let old = attributes(&extension.data).ok_or_else(invalid)?;
            let others = old.iter().filter(|attribute| attribute.key != key);
            let mut data: Vec<u8> = others
                .flat_map(|attribute| attribute.bytes)
                .copied()
                .collect();
            // The last header wins.
            data.extend(new.take().unwrap_or_default());
            if data != extension.data {
                extension.set_data(data);
            }
        }
        self.extensions
            .retain(|extension| !extension.is_pax() || !extension.data.is_empty());
        if let Some(data) = new {
            let extension = Extension::new(PAX, PAX_HEADER, data, &self.header);
            self.extensions.push(extension);
        }
        Ok(())
    }

    pub fn write(&self, output: &mut Vec<u8>) {
        for extension in &self.extensions {
            extension.write(output);
        }
        output.extend_from_slice(&self.header);
    }
}

/// A record in the data of a pax header, such as "11 path=ab\n".
struct Attribute<'a> {
    bytes: &'a [u8],
    key: &'a [u8],
    value: &'a [u8],
}

/// Splits the data of a pax header. Returns `None` if it is invalid.
fn attributes(mut data: &[u8]) -> Option<Vec<Attribute<'_>>> {
    let mut found = Vec::new();
    while !data.is_empty() {
        let space = data.iter().position(|byte| *byte == b' ')?;
        let length: usize = std::str::from_utf8(&data[..space]).ok()?.parse().ok()?;
        let bytes = data.get(..length)?;
        let content = bytes.get(space + 1..)?.strip_suffix(b"\n")?;
        let equals = content.iter().position(|byte| *byte == b'=')?;
        found.push(Attribute {
            bytes,
            key: &content[..equals],
            value: &content[equals + 1..],
        });
        data = &data[length..];
    }
    Some(found)
}

/// Creates a record of a pax header. The length at the start includes its own digits.
fn attribute(key: &[u8], value: &[u8]) -> Vec<u8> {
    let rest = key.len() + value.len() + b" =\n".len();
    let mut length = rest + 1;
    while length != rest + length.to_string().len() {
        length = rest + length.to_string().len();
    }
    [length.to_string().as_bytes(), b" ", key, b"=", value, b"\n"].concat()
}

/// Reads an octal number.
fn number(field: &[u8]) -> Option<usize> {
    let text = std::str::from_utf8(field).ok()?;
    match text.trim_matches([' ', '\0']) {
        "" => Some(0),
        text => usize::from_str_radix(text, 8).ok(),
    }
}

fn until_zero(field: &[u8]) -> &[u8] {
    let end = field.iter().position(|byte| *byte == 0);
    &field[..end.unwrap_or(field.len())]
}

/// Returns the part of a text that fits into a header.
fn shorten(text: &[u8]) -> &[u8] {
    if text.len() <= NAME.len() {
        return text;
    }
    let start = &text[..NAME.len()];
    match std::str::from_utf8(start) {
        // The end can be a part of a character.
        Err(error) if error.error_len().is_none() => &start[..error.valid_up_to()],
        _ => start,
    }
}

/// Writes a text into a field, and fills the rest with zeros.
fn put(header: &mut Block, field: std::ops::Range<usize>, text: &[u8]) {
    let field = &mut header[field];
    field.fill(0);
    field[..text.len()].copy_from_slice(text);
}

/// Calculates the checksum of a header. The field itself counts as spaces.
fn set_checksum(header: &mut Block) {
    header[CHECKSUM].fill(b' ');
    let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
    header[CHECKSUM].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "an additional header is invalid",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(name: &[u8], kind: u8) -> Block {
        let mut header = [0; BLOCK_SIZE];
        put(&mut header, NAME, name);
        put(&mut header, SIZE, b"00000000000");
        put(&mut header, MAGIC, USTAR);
        header[KIND] = kind;
        set_checksum(&mut header);
        header
    }

    fn member(extensions: Vec<Extension>) -> Member {
        Member {
            extensions,
            header: header(b"short", b'1'),
        }
    }

    fn pax(records: &[(&[u8], &[u8])]) -> Extension {
        let data = records
            .iter()
            .flat_map(|(key, value)| attribute(key, value));
        Extension::new(PAX, b"x", data.collect(), &header(b"", b'0'))
    }

    /// Writes the headers, and reads them again.
    fn copy(member: &Member) -> Member {
        let mut data = Vec::new();
        member.write(&mut data);
        assert_eq!(data.len() % BLOCK_SIZE, 0);
        let copy = Member::read(&mut data.as_slice()).unwrap();
        assert_eq!(copy, *member);
        copy
    }

    #[test]
    fn the_length_of_an_attribute_includes_its_digits() {
        assert_eq!(attribute(b"path", b"ab"), b"11 path=ab\n");
        // One digit more changes the length again.
        assert_eq!(attribute(b"a", b"1234"), b"9 a=1234\n");
        assert_eq!(attribute(b"a", b"12345"), b"11 a=12345\n");
        for length in 0..2000 {
            let value = vec![b'x'; length];
            let data = attribute(b"key", &value);
            assert_eq!(attributes(&data).unwrap()[0].value, value);
        }
    }

    #[test]
    fn a_name_goes_to_the_place_that_it_needs() {
        let mut changed = member(Vec::new());
        changed.set_name(b"new", true).unwrap();
        assert!(changed.extensions.is_empty());
        assert_eq!(copy(&changed).name(), b"new");

        for name in ["資料", &"n".repeat(101)] {
            let mut changed = member(Vec::new());
            changed.set_name(name.as_bytes(), true).unwrap();
            assert_eq!(changed.attribute(PATH), Some(name.as_bytes()));
            assert_eq!(copy(&changed).name(), name.as_bytes());
        }

        let long = [0x8e; 101];
        let mut changed = member(Vec::new());
        changed.set_name(&long, false).unwrap();
        assert_eq!(changed.extensions[0].kind(), LONG_NAME);
        assert_eq!(copy(&changed).name(), long);
        changed.set_name(b"new", true).unwrap();
        assert!(changed.extensions.is_empty());
    }

    #[test]
    fn a_new_name_keeps_the_other_attributes() {
        let first = pax(&[(PATH, b"old"), (b"a", b"1"), (b"b", b"=\n\0")]);
        let second = pax(&[(PATH, b"newer"), (b"c", b"")]);
        let mut changed = member(vec![first, second]);
        assert_eq!(changed.name(), b"newer");
        changed.set_name(b"new", true).unwrap();
        changed.set_target("先".as_bytes(), true).unwrap();
        let changed = copy(&changed);
        assert_eq!(
            (changed.name(), changed.target()),
            (b"new".to_vec(), "先".as_bytes())
        );
        for (key, value) in [(b"a", &b"1"[..]), (b"b", b"=\n\0"), (b"c", b"")] {
            assert_eq!(changed.attribute(key), Some(value));
        }
        let paths = changed.extensions.iter().flat_map(|extension| {
            let found = attributes(&extension.data).unwrap().into_iter();
            found.filter(|attribute| attribute.key == PATH)
        });
        assert_eq!(paths.count(), 1);
    }

    #[test]
    fn the_first_part_of_a_long_name_disappears() {
        let mut member = member(Vec::new());
        put(&mut member.header, PREFIX, b"folder");
        assert_eq!(member.name(), b"folder/short");
        member.set_name(b"new", true).unwrap();
        assert_eq!(copy(&member).name(), b"new");
        // The program star stores times in the end of the field.
        put(&mut member.header, STAR_MAGIC, b"tar\0");
        put(&mut member.header, 476..500, b"times");
        member.set_name(b"newer", true).unwrap();
        assert_eq!(&member.header[476..481], b"times");
    }

    #[test]
    fn a_link_can_become_a_file() {
        let mut member = member(vec![pax(&[(LINK_PATH, b"a")])]);
        member.make_file().unwrap();
        assert!(member.extensions.is_empty());
        assert!(member.target().is_empty());
        assert_eq!(member.header[KIND], FILE);
    }

    #[test]
    fn an_invalid_header_is_an_error() {
        let mut data = Vec::new();
        let mut extension = pax(&[(PATH, b"a")]);
        extension.set_data(b"99 path=a\n".to_vec());
        extension.write(&mut data);
        data.extend_from_slice(&header(b"a", b'0'));
        let mut member = Member::read(&mut data.as_slice()).unwrap();
        assert!(member.set_name(b"b", true).is_err());
        assert!(Member::read(&mut &data[..BLOCK_SIZE + 10]).is_err());
        put(&mut extension.header, SIZE, b"77777777777");
        let mut data = Vec::new();
        extension.write(&mut data);
        assert!(Member::read(&mut data.as_slice()).is_err());
    }
}
