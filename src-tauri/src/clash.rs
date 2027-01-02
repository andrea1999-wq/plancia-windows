//! Something with this name is already there, and only the user knows what is to become of the two. All of it is asked
//! before the first byte is sent: first the folders, then the files, also those in folders that are merged.
use crate::{files::Entry, tr, transfer::free_name};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Want {
    /// What arrives gets the next free name, a folder with everything in it.
    Both,
    /// It takes the place of the file. Two folders become one.
    Replace,
    Skip,
}
impl Want {
    pub fn read(t: &str) -> Option<Self> {
        Some(match t {
            "both" => Self::Both,
            "replace" => Self::Replace,
            "skip" => Self::Skip,
            _ => return None,
        })
    }
}

/// One of the two. What isn't known isn't shown.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Side {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Seconds since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time: Option<i64>,
    /// How many there are in a folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<usize>,
}
impl Side {
    pub fn file(size: u64, time: i64) -> Self {
        Self { size: Some(size), time: Some(time).filter(|t| *t > 0), files: None }
    }
    pub fn of(e: &Entry) -> Self {
        if e.dir {
            Self { time: Some(e.mtime).filter(|t| *t > 0), ..Self::default() }
        } else {
            Self::file(e.size, e.mtime)
        }
    }
}
#[derive(Serialize, Clone, Debug)]
pub struct Clash {
    /// Below the target folder, as it is called there.
    pub path: String,
    /// What arrives is a folder.
    pub dir: bool,
    pub new: Side,
    pub old: Side,
    /// What it will be called if both stay.
    pub next: String,
    /// Is the new one newer? Nothing if that isn't certain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newer: Option<bool>,
    /// Why it can't take the other one's place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no: Option<String>,
}
impl Clash {
    pub fn new(path: String, dir: bool, [new, old]: [Side; 2], next: String, no: Option<String>) -> Self {
        let newer = new.time.zip(old.time).filter(|_| !dir).and_then(|(a, b)| {
            // Some servers only know minutes, and count them in their own time of day.
            let sure = a != b && (b % 60 != 0 || (a - b).abs() > 26 * 3600);
            sure.then_some(a > b)
        });
        Self { path, dir, new, old, next, newer, no }
    }
}
/// Where a file is to go there is a folder, or the other way round.
pub fn other_kind(dir: bool) -> String {
    if dir { tr!("Esiste già un file con questo nome") } else { tr!("Esiste già una cartella con questo nome") }
}

/// The names that are taken in each folder, by what is there and by what is on its way. Capitals make no difference: some
/// disks wouldn't know the two apart.
#[derive(Default)]
pub struct Names(HashMap<String, HashSet<String>>);
impl Names {
    pub fn take<'a>(&mut self, dir: &str, names: impl IntoIterator<Item = &'a str>) {
        self.0.entry(dir.into()).or_default().extend(names.into_iter().map(str::to_lowercase))
    }
    /// The next free one, and nobody else gets it.
    pub fn next(&mut self, dir: &str, name: &str, folder: bool) -> String {
        let taken = self.0.entry(dir.into()).or_default();
        let next = free_name(name, folder, |n| taken.contains(&n.to_lowercase()));
        taken.insert(next.to_lowercase());
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        let mut n = Names::default();
        n.take("/c", ["Conf.yml", "conf (2).yml", "sito"]);
        assert_eq!(n.next("/c", "conf.yml", false), "conf (3).yml");
        assert_eq!(n.next("/c", "CONF.yml", false), "CONF (4).yml");
        assert_eq!((n.next("/c", "sito", true), n.next("/d", "sito", true)), ("sito (2)".into(), "sito (2)".into()))
    }
    #[test]
    fn which_is_newer() {
        let of = |new, old| {
            let sides = [Side::file(1, new), Side::file(1, old)];
            Clash::new("x".into(), false, sides, String::new(), None).newer
        };
        assert_eq!((of(2001, 1001), of(1001, 2001), of(1001, 1001)), (Some(true), Some(false), None));
        // Only minutes: it may be another time zone.
        assert_eq!((of(5001, 1200), of(200_001, 1200), of(0, 1001)), (None, Some(true), None))
    }
}
