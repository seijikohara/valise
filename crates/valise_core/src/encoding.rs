//! The character encodings of names.

use std::borrow::Cow;

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::Encoding;
use serde::{Deserialize, Serialize};

/// The characters 0x80 to 0xFF of the code page 437.
const CP437: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";
/// The characters 0x80 to 0xFF of the code page 850.
const CP850: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜø£Ø×ƒáíóúñÑªº¿®¬½¼¡«»░▒▓│┤ÁÂÀ©╣║╗╝¢¥┐└┴┬├─┼ãÃ╚╔╩╦╠═╬¤ðÐÊËÈıÍÎÏ┘┌█▄¦Ì▀ÓßÔÒõÕµþÞÚÛÙýÝ¯´\u{ad}±‗¾¶§÷¸°¨·¹³²■\u{a0}";
/// The letters outside ASCII that are frequent in names with Western languages.
const FREQUENT_LETTERS: &str = "äöüßÄÖÜéèêëàâçîïôûùœæåøÅÆØñÑáíóúãõÉÀÇÊÍÓÁÚìòì¿¡";

/// The number of bytes outside ASCII that is enough for a guess without the
/// language of the user. Eight East Asian characters have this length.
const CLEAR_EVIDENCE: usize = 16;

/// The control characters that a text file can contain: tab, line feed, form feed,
/// carriage return, and escape.
const TEXT_CONTROLS: [u8; 5] = [b'\t', b'\n', 0x0C, b'\r', 0x1B];
/// The largest number of bytes of a character in UTF-8.
const LONGEST_CHARACTER: usize = 4;

/// The character encoding of the names in an archive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NameEncoding {
    /// Unicode.
    Utf8,
    /// Japanese Windows and old Macs.
    ShiftJis,
    /// Japanese Unix.
    EucJp,
    /// Simplified Chinese. The encoding contains GBK and GB 2312.
    Gb18030,
    /// Traditional Chinese.
    Big5,
    /// Korean.
    EucKr,
    /// The first code page of MS-DOS. The ZIP format uses it by default.
    Cp437,
    /// The code page of MS-DOS for Western Europe.
    Cp850,
    /// Windows in Western Europe and in America.
    Windows1252,
    /// Old Macs in Western Europe and in America.
    MacRoman,
}

impl NameEncoding {
    /// All encodings in the order for a menu.
    pub const ALL: [Self; 10] = [
        Self::Utf8,
        Self::ShiftJis,
        Self::EucJp,
        Self::Gb18030,
        Self::Big5,
        Self::EucKr,
        Self::Cp437,
        Self::Cp850,
        Self::Windows1252,
        Self::MacRoman,
    ];

    /// Returns the name for a menu.
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "Unicode (UTF-8)",
            Self::ShiftJis => "Japanese (Shift_JIS)",
            Self::EucJp => "Japanese (EUC-JP)",
            Self::Gb18030 => "Simplified Chinese (GB 18030)",
            Self::Big5 => "Traditional Chinese (Big5)",
            Self::EucKr => "Korean (EUC-KR)",
            Self::Cp437 => "Latin (MS-DOS, CP437)",
            Self::Cp850 => "Western European (MS-DOS, CP850)",
            Self::Windows1252 => "Western European (Windows-1252)",
            Self::MacRoman => "Western European (Mac OS Roman)",
        }
    }

    /// Turns the bytes of a name into text. Invalid bytes become U+FFFD.
    pub fn decode(self, name: &[u8]) -> Cow<'_, str> {
        let table = match self {
            Self::Utf8 => return String::from_utf8_lossy(name),
            Self::Cp437 => CP437,
            Self::Cp850 => CP850,
            Self::ShiftJis => return decode(encoding_rs::SHIFT_JIS, name),
            Self::EucJp => return decode(encoding_rs::EUC_JP, name),
            Self::Gb18030 => return decode(encoding_rs::GB18030, name),
            Self::Big5 => return decode(encoding_rs::BIG5, name),
            Self::EucKr => return decode(encoding_rs::EUC_KR, name),
            Self::Windows1252 => return decode(encoding_rs::WINDOWS_1252, name),
            Self::MacRoman => return decode(encoding_rs::MACINTOSH, name),
        };
        if name.is_ascii() {
            return String::from_utf8_lossy(name);
        }
        let characters: Vec<char> = table.chars().collect();
        name.iter()
            .map(|byte| match byte.checked_sub(0x80) {
                None => char::from(*byte),
                Some(index) => characters[usize::from(index)],
            })
            .collect()
    }
}

/// Decodes text without the special treatment of a byte order mark.
fn decode<'a>(encoding: &'static Encoding, name: &'a [u8]) -> Cow<'a, str> {
    encoding.decode_without_bom_handling(name).0
}

/// Finds the encoding of the names of one archive. The names come from one
/// program, so all of them have the same encoding.
///
/// `language` is the preferred language of the user, such as "ja-JP". A region also
/// works, such as in "en-JP". It decides about short names, which are often valid
/// in more than one encoding.
pub fn detect_encoding<'a>(
    names: impl IntoIterator<Item = &'a [u8]>,
    language: Option<&str>,
) -> NameEncoding {
    let names: Vec<&[u8]> = names.into_iter().filter(|name| !name.is_ascii()).collect();
    if names.iter().all(|name| std::str::from_utf8(name).is_ok()) {
        return NameEncoding::Utf8;
    }
    if names.iter().all(|name| has_only_single_letters(name)) {
        return western_encoding(&names);
    }
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    for name in &names {
        detector.feed(name, false);
        // The line break separates the names.
        detector.feed(b"\n", false);
    }
    detector.feed(b"", true);
    let evidence = names.iter().flat_map(|name| name.iter());
    let has_clear_evidence = evidence.filter(|byte| !byte.is_ascii()).count() >= CLEAR_EVIDENCE;
    let guess = |domain| east_asian(detector.guess(domain, Utf8Detection::Deny));
    // The detector trusts the domain more than the bytes.
    guess(None)
        .filter(|_| has_clear_evidence)
        .or_else(|| guess(Some(language.and_then(top_level_domain)?)))
        .or_else(|| guess(None))
        .unwrap_or_else(|| western_encoding(&names))
}

/// Turns the content of a text file into text. Returns `None` if the file contains
/// other data.
///
/// `is_complete` is `false` if `data` is only the start of the file. In this case,
/// the last character can be incomplete. `language` is the preferred language of
/// the user, as in [`detect_encoding`].
pub fn decode_text(data: &[u8], is_complete: bool, language: Option<&str>) -> Option<String> {
    if let Some((encoding, length)) = Encoding::for_bom(data) {
        let (text, has_errors) = encoding.decode_without_bom_handling(&data[length..]);
        return (!has_errors || !is_complete).then(|| text.into_owned());
    }
    let is_control = |byte: &u8| *byte < b' ' && !TEXT_CONTROLS.contains(byte);
    if data.iter().any(is_control) {
        return None;
    }
    let error = match std::str::from_utf8(data) {
        Ok(text) => return Some(text.to_owned()),
        Err(error) => error,
    };
    let is_cut = |start: usize| !is_complete && data.len() - start < LONGEST_CHARACTER;
    if error.error_len().is_none() && is_cut(error.valid_up_to()) {
        let text = String::from_utf8_lossy(&data[..error.valid_up_to()]);
        return Some(text.into_owned());
    }
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(data, is_complete);
    let domain = language.and_then(top_level_domain);
    let encoding = detector.guess(domain, Utf8Detection::Deny);
    let (text, has_errors) = encoding.decode_without_bom_handling(data);
    let has_errors = has_errors
        && !text
            .find(char::REPLACEMENT_CHARACTER)
            .is_some_and(|start| !is_complete && text[start..].chars().count() == 1);
    (!has_errors).then(|| {
        text.trim_end_matches(char::REPLACEMENT_CHARACTER)
            .to_owned()
    })
}

/// Converts the result of the detector. Returns `None` for an encoding with one
/// byte for each character.
fn east_asian(guess: &'static Encoding) -> Option<NameEncoding> {
    [
        (encoding_rs::SHIFT_JIS, NameEncoding::ShiftJis),
        (encoding_rs::EUC_JP, NameEncoding::EucJp),
        (encoding_rs::GBK, NameEncoding::Gb18030),
        (encoding_rs::GB18030, NameEncoding::Gb18030),
        (encoding_rs::BIG5, NameEncoding::Big5),
        (encoding_rs::EUC_KR, NameEncoding::EucKr),
    ]
    .into_iter()
    .find_map(|(encoding, name)| (encoding == guess).then_some(name))
}

/// Returns the domain that the detector connects with a language or a region.
fn top_level_domain(language: &str) -> Option<&'static [u8]> {
    let mut parts = language.split(['-', '_']);
    let language = parts.next()?;
    let has_part = |names: &[&str]| parts.clone().any(|part| names.contains(&part));
    match language {
        "ja" => Some(b"jp"),
        "ko" => Some(b"kr"),
        "zh" if has_part(&["Hant", "TW", "HK", "MO"]) => Some(b"tw"),
        "zh" => Some(b"cn"),
        _ if has_part(&["JP"]) => Some(b"jp"),
        _ if has_part(&["KR"]) => Some(b"kr"),
        _ if has_part(&["TW", "HK", "MO"]) => Some(b"tw"),
        _ if has_part(&["CN"]) => Some(b"cn"),
        _ => None,
    }
}

/// Returns whether each character outside ASCII is alone between ASCII letters,
/// such as in "Müller". East Asian names have such characters side by side.
fn has_only_single_letters(name: &[u8]) -> bool {
    let is_letter = |index: usize| name.get(index).is_some_and(u8::is_ascii_alphabetic);
    let is_ascii = |index: usize| name.get(index).is_none_or(u8::is_ascii);
    name.iter().enumerate().all(|(index, byte)| {
        let before = index.checked_sub(1);
        byte.is_ascii()
            || (before.is_none_or(is_ascii)
                && is_ascii(index + 1)
                && (before.is_some_and(is_letter) || is_letter(index + 1))
                // A backslash can be the second byte of a Japanese character.
                && name.get(index + 1) != Some(&b'\\'))
    })
}

/// Finds the encoding with one byte for each character that gives the most
/// probable text.
fn western_encoding(names: &[&[u8]]) -> NameEncoding {
    // The order decides if the texts are equally probable.
    [
        NameEncoding::Cp437,
        NameEncoding::Windows1252,
        NameEncoding::Cp850,
        NameEncoding::MacRoman,
    ]
    .into_iter()
    .rev()
    .max_by_key(|encoding| -> i64 {
        names
            .iter()
            .map(|name| western_score(&encoding.decode(name)))
            .sum()
    })
    .unwrap_or(NameEncoding::Cp437)
}

/// Rates how probable a text is in a Western language.
fn western_score(text: &str) -> i64 {
    let mut score = 0;
    let mut previous = ' ';
    for character in text.chars() {
        if !character.is_ascii() {
            score += match character {
                // "cafÚ" is a sign for the wrong code page.
                _ if character.is_uppercase() && previous.is_lowercase() => -2,
                _ if FREQUENT_LETTERS.contains(character) => 3,
                _ if character.is_alphabetic() => 1,
                _ if character.is_control() => -5,
                _ => -3,
            };
        }
        previous = character;
    }
    score
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(encoding: &'static Encoding, names: &[&str]) -> Vec<Vec<u8>> {
        names
            .iter()
            .map(|name| {
                let (bytes, _, has_errors) = encoding.encode(name);
                assert!(!has_errors, "{name}");
                bytes.into_owned()
            })
            .collect()
    }

    fn detect(names: &[Vec<u8>], language: Option<&str>) -> NameEncoding {
        detect_encoding(names.iter().map(Vec::as_slice), language)
    }

    #[test]
    fn ascii_and_unicode_names_are_utf_8() {
        assert_eq!(detect(&[], None), NameEncoding::Utf8);
        assert_eq!(detect(&[b"a.txt".to_vec()], None), NameEncoding::Utf8);
        let names = ["資料.txt".as_bytes().to_vec(), b"b".to_vec()];
        assert_eq!(detect(&names, Some("ja-JP")), NameEncoding::Utf8);
    }

    #[test]
    fn finds_japanese_names_without_a_hint() {
        let names = [
            "見積書_2024年度.xlsx",
            "議事録/第1回ミーティング.docx",
            "写真/旅行の思い出.jpg",
        ];
        let names = |encoding| encode(encoding, &names);
        let shift_jis = names(encoding_rs::SHIFT_JIS);
        assert_eq!(detect(&shift_jis, None), NameEncoding::ShiftJis);
        let euc_jp = names(encoding_rs::EUC_JP);
        assert_eq!(detect(&euc_jp, None), NameEncoding::EucJp);
    }

    #[test]
    fn the_language_decides_about_a_short_name() {
        for name in [
            "資料.txt",
            "表.csv",
            "ソ.txt",
            "新しいフォルダー/",
            "ﾃｽﾄ.txt",
        ] {
            let names = encode(encoding_rs::SHIFT_JIS, &[name]);
            assert_eq!(
                detect(&names, Some("ja-JP")),
                NameEncoding::ShiftJis,
                "{name}"
            );
        }
    }

    #[test]
    fn finds_chinese_and_korean_names() {
        let names = encode(
            encoding_rs::GBK,
            &["新建文件夹/我的文档.txt", "照片/北京旅游.jpg"],
        );
        assert_eq!(detect(&names, None), NameEncoding::Gb18030);
        assert_eq!(detect(&names, Some("ja")), NameEncoding::Gb18030);
        let names = encode(
            encoding_rs::BIG5,
            &["新增資料夾/我的文件.txt", "照片/台北旅遊.jpg"],
        );
        assert_eq!(detect(&names, None), NameEncoding::Big5);
        let names = encode(
            encoding_rs::EUC_KR,
            &["새 폴더/회의록.txt", "사진/여행.jpg"],
        );
        assert_eq!(detect(&names, None), NameEncoding::EucKr);
    }

    #[test]
    fn finds_western_names() {
        let names = ["Müller/Übersicht.txt", "café.txt", "Größe.pdf"];
        let windows = encode(encoding_rs::WINDOWS_1252, &names);
        assert_eq!(detect(&windows, None), NameEncoding::Windows1252);
        assert_eq!(detect(&windows, Some("ja-JP")), NameEncoding::Windows1252);
        // The bytes of MS-DOS.
        let dos = [
            b"M\x81ller/\x9abersicht.txt".to_vec(),
            b"caf\x82.txt".to_vec(),
            b"Gr\x94\xe1e.pdf".to_vec(),
        ];
        assert_eq!(detect(&dos[..2], None), NameEncoding::Cp437);
        assert_eq!(detect(&dos[..2], Some("ja-JP")), NameEncoding::Cp437);
        let mac = [b"M\x9fller.txt".to_vec(), b"caf\x8e.txt".to_vec()];
        assert_eq!(detect(&mac, None), NameEncoding::MacRoman);
    }

    #[test]
    fn decodes_the_code_pages_of_ms_dos() {
        assert_eq!(CP437.chars().count(), 128);
        assert_eq!(CP850.chars().count(), 128);
        assert_eq!(
            NameEncoding::Cp437.decode(b"caf\x82 \xe1\xff"),
            "café ß\u{a0}"
        );
        assert_eq!(NameEncoding::Cp850.decode(b"\x9b\x9d"), "øØ");
        assert_eq!(NameEncoding::Cp437.decode(b"plain"), "plain");
    }

    #[test]
    fn an_invalid_byte_becomes_a_replacement() {
        assert_eq!(NameEncoding::ShiftJis.decode(b"\x8e\x91\xff"), "資\u{fffd}");
        assert_eq!(NameEncoding::Utf8.decode(b"a\xff"), "a\u{fffd}");
    }

    #[test]
    fn a_backslash_can_be_a_part_of_a_character() {
        let name = encode(encoding_rs::SHIFT_JIS, &["表"]);
        assert_eq!(name[0], b"\x95\\");
        assert_eq!(NameEncoding::ShiftJis.decode(&name[0]), "表");
    }

    #[test]
    fn reads_the_language_of_the_user() {
        assert_eq!(top_level_domain("ja"), Some(&b"jp"[..]));
        assert_eq!(top_level_domain("zh-Hant-JP"), Some(&b"tw"[..]));
        assert_eq!(top_level_domain("zh_TW"), Some(&b"tw"[..]));
        assert_eq!(top_level_domain("zh-Hans"), Some(&b"cn"[..]));
        assert_eq!(top_level_domain("en-JP"), Some(&b"jp"[..]));
        assert_eq!(top_level_domain("de-DE"), None);
        assert_eq!(top_level_domain(""), None);
    }

    #[test]
    fn the_content_of_a_file_becomes_text() {
        let decode = |data: &[u8]| decode_text(data, true, Some("ja-JP"));
        assert_eq!(decode("旅程".as_bytes()).as_deref(), Some("旅程"));
        assert_eq!(decode(b"\xEF\xBB\xBFtrip").as_deref(), Some("trip"));
        assert_eq!(decode(b"\xFF\xFEt\0r\0").as_deref(), Some("tr"));
        let japanese = encode(encoding_rs::SHIFT_JIS, &["月曜日に京都へ行きます。"]);
        assert_eq!(
            decode(&japanese[0]).as_deref(),
            Some("月曜日に京都へ行きます。")
        );
        assert_eq!(decode(b"\x7FELF\0\x01"), None);
    }

    #[test]
    fn the_start_of_a_file_can_end_in_a_character() {
        let text = "旅程".as_bytes();
        assert_eq!(decode_text(&text[..5], false, None).as_deref(), Some("旅"));
        let japanese = &encode(encoding_rs::SHIFT_JIS, &["月曜日に京都へ行きます"])[0];
        let start = &japanese[..japanese.len() - 1];
        assert_eq!(
            decode_text(start, false, Some("ja")).as_deref(),
            Some("月曜日に京都へ行きま")
        );
    }
}
