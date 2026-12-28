//! The devices this computer trusts: the ones allowed to connect without
//! asking, and the ones remembered after a two-step code. This part (the file
//! of the first kind, and how the list is handed to the app) has no Windows
//! dependency, so its tests run everywhere; `config` and `manage` use it.
#![cfg_attr(not(windows), allow(dead_code))]

/// A device allowed through "ask to connect" without asking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allowed {
    pub address: String,
    /// When, in seconds since 1970, and the name it had then (both missing on
    /// entries of older versions).
    pub added: Option<u64>,
    pub name: Option<String>,
}

/// Reads the file: `address`, then maybe a tab, the time, a tab and the name.
pub fn parse_allowed(text: &str) -> Vec<Allowed> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('\t').map(str::trim);
            let address = parts.next().filter(|a| !a.is_empty())?.to_owned();
            Some(Allowed {
                address,
                added: parts.next().and_then(|s| s.parse().ok()),
                name: parts.next().filter(|n| !n.is_empty()).map(clean),
            })
        })
        .collect()
}

/// The file's text for `list`.
pub fn allowed_text(list: &[Allowed]) -> String {
    list.iter()
        .map(|d| match d.added {
            Some(added) => {
                let name = d.name.as_deref().map(clean).unwrap_or_default();
                format!("{}\t{added}\t{name}\n", d.address)
            }
            None => format!("{}\n", d.address),
        })
        .collect()
}

/// One entry of the list the app shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Allowed without asking.
    Ask,
    /// Remembered after the two-step code.
    Code,
}

/// Which device to remove, as the app names it (`ask:<address>`,
/// `code:<hash>` or `all`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Which {
    All,
    One(Kind, String),
}

pub fn parse_which(text: &str) -> Option<Which> {
    if text == "all" {
        return Some(Which::All);
    }
    let (kind, id) = text.split_once(':')?;
    let kind = match kind {
        "ask" => Kind::Ask,
        "code" => Kind::Code,
        _ => return None,
    };
    let safe = |c: char| c.is_ascii_hexdigit() || matches!(c, '.' | ':');
    (!id.is_empty() && id.len() <= 64 && id.chars().all(safe))
        .then(|| Which::One(kind, id.to_owned()))
}

/// The value the app reads for one device: id, time added, address and name,
/// with tabs between them.
pub fn line(
    kind: Kind,
    id: &str,
    added: Option<u64>,
    address: Option<&str>,
    name: Option<&str>,
) -> String {
    let kind = match kind {
        Kind::Ask => "ask",
        Kind::Code => "code",
    };
    format!(
        "{kind}:{id}\t{}\t{}\t{}",
        added.map(|t| t.to_string()).unwrap_or_default(),
        address.map(clean).unwrap_or_default(),
        name.map(clean).unwrap_or_default(),
    )
}

/// `text` without anything that could break a line or a column.
fn clean(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(100).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_and_new_entries_are_read_and_written_again() {
        let text = "100.64.0.1\n\n100.64.0.2\t1700000000\ttablet.example.com\nfd7a::1\t17\t\n";
        let list = parse_allowed(text);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].address, "100.64.0.1");
        assert_eq!((list[0].added, &list[0].name), (None, &None));
        assert_eq!(list[1].added, Some(1_700_000_000));
        assert_eq!(list[1].name.as_deref(), Some("tablet.example.com"));
        assert_eq!(list[2].name, None);
        assert_eq!(parse_allowed(&allowed_text(&list)), list);
        // Older versions look for lines that are just the address.
        assert!(allowed_text(&list).lines().any(|l| l == "100.64.0.1"));
    }

    #[test]
    fn only_plain_ids_are_accepted() {
        assert_eq!(parse_which("all"), Some(Which::All));
        assert_eq!(
            parse_which("ask:fd7a:115c::1"),
            Some(Which::One(Kind::Ask, "fd7a:115c::1".into()))
        );
        let hash = "ab".repeat(32);
        assert_eq!(
            parse_which(&format!("code:{hash}")),
            Some(Which::One(Kind::Code, hash))
        );
        for bad in [
            "",
            "ask:",
            "ask",
            "x:1",
            "code:../a",
            "ask:1 2",
            "code:a\"b",
        ] {
            assert_eq!(parse_which(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_line_for_the_app_has_four_columns_whatever_the_name() {
        let l = line(
            Kind::Ask,
            "1.2.3.4",
            Some(5),
            Some("1.2.3.4"),
            Some("a\tb\nc"),
        );
        assert_eq!(l, "ask:1.2.3.4\t5\t1.2.3.4\tabc");
        assert_eq!(line(Kind::Code, "ff", None, None, None), "code:ff\t\t\t");
    }
}
