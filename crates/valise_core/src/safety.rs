//! The rules that keep an extraction inside its folder.

use std::fmt;

/// The longest name that APFS accepts, in UTF-16 units.
const LONGEST_NAME: usize = 255;
/// The longest path that macOS accepts, in bytes. The path of the destination
/// needs a part of it, so an extraction can still fail with a shorter path. The target
/// of a link has the same limit.
pub(crate) const LONGEST_PATH: usize = 1023;
/// macOS follows at most this number of links in one path.
const MAXIMUM_LINKS: usize = 32;
/// The name that leads to the resource fork of a file. macOS does not treat it as
/// a normal name.
const RESOURCE_FORK: &str = "..namedfork";

/// Explains why Valise does not extract an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refusal {
    /// The path starts at the root of a disk.
    AbsolutePath,
    /// The path contains "..".
    ParentFolder,
    /// The name is empty, contains a zero byte, or has a special meaning.
    InvalidName,
    /// The name, the path, or the target of the link is longer than macOS allows.
    TooLong,
    /// The item is inside another item that is not a folder. A write through a
    /// symbolic link has this form.
    NotInFolder,
    /// The link leads out of the extracted items.
    LinkOutside,
    /// The archive does not contain the target of the hard link.
    MissingTarget,
    /// The item is a device, a pipe, or a socket.
    Special,
    /// The item has the name of a file with metadata of the Mac, and its content is not
    /// readable. The item can also be an ordinary file.
    Unidentified,
    /// The volume keeps the extended attributes of the file "a" in the file "._a", and the
    /// item is an ordinary file with such a name.
    ReservedName,
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::AbsolutePath => "The path starts at the root of the disk",
            Self::ParentFolder => "The path leads out of the folder",
            Self::InvalidName => "The name is invalid",
            Self::TooLong => "The name or the link is too long",
            Self::NotInFolder => "The item is inside a file or a link",
            Self::LinkOutside => "The link leads out of the folder",
            Self::MissingTarget => "The archive does not contain the target of the link",
            Self::Special => "The item is a device",
            Self::Unidentified => "Valise cannot read the item",
            Self::ReservedName => "The volume reserves the name for the attributes of another file",
        })
    }
}

/// Splits the path of an item into its parts. A path such as "./" has no part.
pub(crate) fn split_path(path: &str) -> Result<Vec<&str>, Refusal> {
    if path.is_empty() || path.contains('\0') {
        return Err(Refusal::InvalidName);
    }
    if path.starts_with('/') || has_drive(path) {
        return Err(Refusal::AbsolutePath);
    }
    if path.len() > LONGEST_PATH {
        return Err(Refusal::TooLong);
    }
    let parts = path.split('/').filter(|part| !matches!(*part, "" | "."));
    let mut result = Vec::new();
    for part in parts {
        if part == ".." {
            return Err(Refusal::ParentFolder);
        }
        if part == RESOURCE_FORK {
            return Err(Refusal::InvalidName);
        }
        if part.encode_utf16().count() > LONGEST_NAME {
            return Err(Refusal::TooLong);
        }
        result.push(part);
    }
    Ok(result)
}

/// Returns whether the path starts with a drive of Windows, such as "C:\".
fn has_drive(path: &str) -> bool {
    matches!(path.as_bytes(), [letter, b':', b'/' | b'\\', ..] if letter.is_ascii_alphabetic())
}

/// The thing with a name in a folder.
pub(crate) enum Found<T> {
    /// An item that is not a symbolic link.
    Item(T),
    /// A symbolic link with its target.
    Link(String),
    Nothing,
}

/// Follows a symbolic link, and returns the items on the final path. `None` in the list
/// stands for a missing item. The result is `None` if the path leaves the root at any
/// time, if a target is invalid or too long, or if the links have no end.
///
/// `position` contains the items on the path from the root to the folder with the link.
/// `find` looks for a name in a folder, and gets `None` for the root. The function
/// calls it at most once for each part of a target.
pub(crate) fn resolve_link<T>(
    mut position: Vec<Option<T>>,
    target: &str,
    find: impl Fn(Option<&T>, &str) -> Found<T>,
) -> Option<Vec<Option<T>>> {
    // The next part is at the end.
    let mut rest = Vec::new();
    let mut next = target.to_owned();
    for _ in 0..MAXIMUM_LINKS {
        let is_usable = !next.is_empty()
            && !next.starts_with('/')
            && !next.contains('\0')
            && next.len() <= LONGEST_PATH;
        if !is_usable {
            return None;
        }
        rest.extend(next.rsplit('/').map(str::to_owned));
        next = loop {
            let Some(part) = rest.pop() else {
                return Some(position);
            };
            let found = match (part.as_str(), position.last()) {
                ("" | ".", _) => continue,
                ("..", _) => {
                    position.pop()?;
                    continue;
                }
                (_, Some(None)) => Found::Nothing,
                (name, folder) => find(folder.and_then(Option::as_ref), name),
            };
            match found {
                Found::Item(item) => position.push(Some(item)),
                Found::Nothing => position.push(None),
                Found::Link(target) => break target,
            }
        };
    }
    None
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, collections::HashMap};

    use super::*;

    #[test]
    fn accepts_normal_paths() {
        assert_eq!(split_path("a/b.txt"), Ok(vec!["a", "b.txt"]));
        assert_eq!(split_path("./a//b/"), Ok(vec!["a", "b"]));
        assert_eq!(split_path("./"), Ok(vec![]));
        // Two dots are only special as a whole part.
        assert_eq!(split_path("a../..b/..."), Ok(vec!["a..", "..b", "..."]));
        assert_eq!(split_path("a: b"), Ok(vec!["a: b"]));
    }

    #[test]
    fn refuses_paths_that_leave_the_folder() {
        for path in ["/etc/passwd", "//a", "C:/a", "c:\\a"] {
            assert_eq!(split_path(path), Err(Refusal::AbsolutePath), "{path}");
        }
        for path in ["..", "../a", "a/../../b", "a/..", "./../a", "a/./../b"] {
            assert_eq!(split_path(path), Err(Refusal::ParentFolder), "{path}");
        }
    }

    #[test]
    fn refuses_names_that_macos_cannot_store() {
        assert_eq!(split_path(""), Err(Refusal::InvalidName));
        assert_eq!(split_path("a\0b"), Err(Refusal::InvalidName));
        assert!(split_path(&"あ".repeat(255)).is_ok());
        assert_eq!(split_path(&"あ".repeat(256)), Err(Refusal::TooLong));
        assert!(split_path(&"a/".repeat(511)).is_ok());
        assert_eq!(split_path(&"a/".repeat(512)), Err(Refusal::TooLong));
    }

    /// Follows a link. All folders exist, and `links` contains the other links.
    fn resolve(folder: &str, target: &str, links: &[(&str, &str)]) -> Option<String> {
        let links: HashMap<_, _> = links.iter().copied().collect();
        let join = |folder: Option<&String>, name: &str| match folder {
            Some(folder) => format!("{folder}/{name}"),
            None => name.to_owned(),
        };
        let mut position: Vec<Option<String>> = Vec::new();
        for name in folder.split('/').filter(|part| !part.is_empty()) {
            let path = join(position.last().and_then(Option::as_ref), name);
            position.push(Some(path));
        }
        let end = resolve_link(position, target, |folder, name| {
            let path = join(folder, name);
            match links.get(path.as_str()) {
                Some(target) => Found::Link((*target).to_owned()),
                None => Found::Item(path),
            }
        })?;
        Some(end.last().cloned().flatten().unwrap_or_default())
    }

    #[test]
    fn a_link_can_stay_inside() {
        assert_eq!(resolve("a", "b", &[]), Some("a/b".to_owned()));
        assert_eq!(resolve("a/b", "../../c", &[]), Some("c".to_owned()));
        assert_eq!(resolve("a", "..", &[]), Some(String::new()));
        assert_eq!(resolve("a", "./b//c", &[]), Some("a/b/c".to_owned()));
        let links = [("a/current", "v1")];
        assert_eq!(resolve("a", "current/x", &links), Some("a/v1/x".to_owned()));
    }

    #[test]
    fn a_link_cannot_leave() {
        assert_eq!(resolve("a", "/etc", &[]), None);
        assert_eq!(resolve("a", "../..", &[]), None);
        assert_eq!(resolve("", "..", &[]), None);
        assert_eq!(resolve("a", "", &[]), None);
        // The path returns to the root, but it was outside before.
        assert_eq!(resolve("a", "../../root/a", &[]), None);
    }

    #[test]
    fn a_link_cannot_leave_through_another_link() {
        // The text of the target looks harmless: "x/.." seems to be "a".
        let links = [("a/x", "../b"), ("b", "c/d")];
        assert_eq!(resolve("a", "x/..", &links), Some("c".to_owned()));
        let links = [("a/x", "..")];
        assert_eq!(resolve("a", "x/..", &links), None);
        let links = [("a/x", "/")];
        assert_eq!(resolve("a", "x/etc", &links), None);
    }

    #[test]
    fn endless_links_have_no_target() {
        let links = [("a", "b"), ("b", "a")];
        assert_eq!(resolve("", "a", &links), None);
    }

    #[test]
    fn a_long_target_is_never_resolved() {
        let longest = "a/".repeat(LONGEST_PATH / 2) + "b";
        assert_eq!(resolve("", &longest, &[]), Some(longest.clone()));
        let long = longest + "c";
        assert_eq!(resolve("", &long, &[]), None);
        assert_eq!(resolve("", "link", &[("link", &long)]), None);
    }

    #[test]
    fn nothing_is_inside_a_missing_item() {
        let find = |folder: Option<&()>, name: &str| {
            assert!(folder.is_none(), "{name} has a missing folder");
            Found::Nothing
        };
        let end = resolve_link(Vec::new(), "a/b/../c", find).unwrap();
        assert_eq!(end, [None, None]);
    }

    #[test]
    fn each_part_of_a_target_needs_one_search() {
        let count = Cell::new(0);
        let target = "a/".repeat(LONGEST_PATH / 2);
        let find = |_: Option<&()>, name: &str| {
            count.set(count.get() + 1);
            match name {
                "link" => Found::Link(target.clone()),
                _ => Found::Item(()),
            }
        };
        let end = resolve_link(Vec::new(), &format!("{}link", "b/".repeat(500)), find).unwrap();
        assert_eq!(end.len(), 500 + LONGEST_PATH / 2);
        assert_eq!(count.get(), 501 + LONGEST_PATH / 2);
    }
}
