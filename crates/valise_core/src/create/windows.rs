//! Finds the names that cause problems on Windows.

use std::{collections::HashMap, fmt};

/// The characters that Windows does not allow in a name. A control character is
/// also invalid.
const FORBIDDEN: [char; 8] = ['<', '>', ':', '"', '|', '?', '*', '\\'];
/// The names of devices.
const RESERVED: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
/// The names of devices that a digit follows.
const RESERVED_WITH_DIGIT: [&str; 2] = ["COM", "LPT"];
/// The longest path in the archive that is safe, in UTF-16 units. Many programs
/// allow 259 units, and the folder of the user needs a part of them.
const LONGEST_PATH: usize = 200;

/// The reason why Windows cannot extract an item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameProblem {
    /// Windows does not allow the character.
    ForbiddenCharacter(char),
    /// The name ends with a dot or a space. Windows removes them.
    TrailingDotOrSpace,
    /// The name belongs to a device, such as "CON" or "nul.txt".
    ReservedName,
    /// Another item in the folder has the same name except for the case. One of
    /// them replaces the other one.
    SameNameExceptCase {
        /// The name of the other item.
        other: String,
    },
    /// The path is so long that many programs cannot open it.
    PathTooLong,
}

impl fmt::Display for NameProblem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ForbiddenCharacter(character) if character.is_control() => {
                formatter.write_str("Windows does not allow the invisible character in the name")
            }
            Self::ForbiddenCharacter(character) => {
                write!(formatter, "Windows does not allow “{character}” in a name")
            }
            Self::TrailingDotOrSpace => {
                formatter.write_str("Windows removes the dot or the space at the end")
            }
            Self::ReservedName => formatter.write_str("Windows uses the name for a device"),
            Self::SameNameExceptCase { other } => {
                write!(formatter, "Windows regards the name as equal to “{other}”")
            }
            Self::PathTooLong => formatter.write_str("The path is too long for many programs"),
        }
    }
}

/// An item that Windows cannot extract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameIssue {
    /// The path in the archive.
    pub path: String,
    /// The reason.
    pub problem: NameProblem,
}

/// Checks the paths of all items. A folder must stand before its content.
pub fn name_issues<'a>(paths: impl Iterator<Item = &'a str>) -> Vec<NameIssue> {
    let mut issues = Vec::new();
    let mut names: HashMap<(&str, String), &str> = HashMap::new();
    for path in paths {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let mut problems = Vec::new();
        problems.extend(name_problem(name));
        // Windows ignores the case of all letters, not only of ASCII.
        let key = (folder, name.to_lowercase());
        if let Some(other) = names.get(&key) {
            problems.push(NameProblem::SameNameExceptCase {
                other: (*other).to_owned(),
            });
        } else {
            names.insert(key, name);
        }
        let length = |text: &str| text.encode_utf16().count();
        // The content of a folder with this problem has the same one.
        if length(path) > LONGEST_PATH && length(folder) <= LONGEST_PATH {
            problems.push(NameProblem::PathTooLong);
        }
        issues.extend(problems.into_iter().map(|problem| NameIssue {
            path: path.to_owned(),
            problem,
        }));
    }
    issues
}

fn name_problem(name: &str) -> Option<NameProblem> {
    let is_forbidden = |c: &char| c.is_control() || FORBIDDEN.contains(c);
    if let Some(character) = name.chars().find(is_forbidden) {
        return Some(NameProblem::ForbiddenCharacter(character));
    }
    if name.ends_with(['.', ' ']) {
        return Some(NameProblem::TrailingDotOrSpace);
    }
    // An extension does not change the meaning.
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_ascii_uppercase();
    let has_digit = || {
        let digit = RESERVED_WITH_DIGIT
            .iter()
            .find_map(|prefix| stem.strip_prefix(prefix));
        digit.is_some_and(|digit| {
            matches!(
                digit,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    };
    (RESERVED.contains(&stem.as_str()) || has_digit()).then_some(NameProblem::ReservedName)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_normal_names() {
        for name in [
            "a.txt",
            ".profile",
            "console",
            "CON1",
            "COM",
            "COM0",
            "COM10",
            "a.con",
            "日本語",
            "a b",
        ] {
            assert_eq!(name_problem(name), None, "{name}");
        }
    }

    #[test]
    fn finds_forbidden_characters() {
        for character in FORBIDDEN.into_iter().chain(['\n', '\u{7f}', '\u{1}']) {
            let expected = Some(NameProblem::ForbiddenCharacter(character));
            assert_eq!(name_problem(&format!("a{character}b")), expected);
        }
    }

    #[test]
    fn finds_names_of_devices() {
        for name in [
            "CON",
            "con",
            "nul.txt",
            "aux.tar.gz",
            "Com1",
            "LPT9.log",
            "COM¹",
            "con .txt",
        ] {
            assert_eq!(
                name_problem(name),
                Some(NameProblem::ReservedName),
                "{name}"
            );
        }
    }

    #[test]
    fn finds_unstable_ends() {
        for name in ["a.", "a ", "..."] {
            let expected = Some(NameProblem::TrailingDotOrSpace);
            assert_eq!(name_problem(name), expected);
        }
    }

    #[test]
    fn finds_names_that_differ_only_in_the_case() {
        let paths = ["d", "d/a", "d/A", "D", "x/a", "É", "é"];
        let issues = name_issues(paths.into_iter());
        let issue = |path: &str, other: &str| NameIssue {
            path: path.to_owned(),
            problem: NameProblem::SameNameExceptCase {
                other: other.to_owned(),
            },
        };
        assert_eq!(
            issues,
            [issue("d/A", "a"), issue("D", "d"), issue("é", "É")]
        );
    }

    #[test]
    fn reports_a_long_path_once() {
        let folder = "f".repeat(LONGEST_PATH - 1);
        let paths = [
            folder.clone(),
            format!("{folder}/"),
            format!("{folder}/a"),
            format!("{folder}/a/b"),
        ];
        let issues = name_issues(paths.iter().map(String::as_str));
        let paths: Vec<&str> = issues
            .iter()
            .filter(|issue| issue.problem == NameProblem::PathTooLong)
            .map(|issue| issue.path.as_str())
            .collect();
        assert_eq!(paths, [format!("{folder}/a")]);
    }
}
