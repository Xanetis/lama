// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! The user's own radio stations (SPEC section 11), kept in `stan.json` and
//! so also in the settings backup. Pure logic; the "Radio" tab is in
//! `ui::radio_view`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::queue::Entry;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Station {
    /// The user's own, or else the one the station tells when it plays.
    #[serde(default)]
    pub name: Option<String>,
    pub address: PathBuf,
}

impl Station {
    /// Nothing if the entry is not a network address.
    pub fn from_entry(e: &Entry) -> Option<Self> {
        crate::audio::is_address(&e.path).then(|| Self {
            name: e.title.is_some().then(|| e.display_title()),
            address: e.path.clone(),
        })
    }

    pub fn entry(&self) -> Entry {
        let mut e = Entry::new(self.address.clone());
        e.title = self.name.clone();
        e
    }

    pub fn title(&self) -> String {
        self.entry().display_title()
    }
}

/// Adds a station at the end, unless its address is there already.
pub fn add(list: &mut Vec<Station>, station: Station) -> bool {
    let new = !list.iter().any(|s| s.address == station.address);
    if new {
        list.push(station);
    }
    new
}

/// Puts `station` in place of the one at `address`; not when the new address
/// belongs to another station.
pub fn change(list: &mut [Station], address: &Path, station: Station) -> bool {
    let taken = |s: &Station| s.address == station.address && s.address != address;
    if list.iter().any(taken) {
        return false;
    }
    let Some(s) = list.iter_mut().find(|s| s.address == address) else {
        return false;
    };
    *s = station;
    true
}

/// A station has told its name; one that has a name keeps it. Returns
/// whether the name is new.
pub fn learn_name(list: &mut [Station], address: &Path, name: &str) -> bool {
    if let Some(s) = list.iter_mut().find(|s| s.address == address)
        && s.name.is_none()
    {
        s.name = Some(name.to_owned());
        return true;
    }
    false
}

/// Moves these stations together, in list order, to insertion slot `to`
/// (0..=len, counted before the move).
pub fn move_to(list: &mut Vec<Station>, chosen: &HashSet<PathBuf>, to: usize) {
    let to = to.min(list.len());
    let is_chosen = |s: &Station| chosen.contains(&s.address);
    let at = list[..to].iter().filter(|s| !is_chosen(s)).count();
    let (block, mut rest): (Vec<_>, Vec<_>) = std::mem::take(list).into_iter().partition(is_chosen);
    rest.splice(at..at, block);
    *list = rest;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn station(name: &str) -> Station {
        Station {
            name: Some(name.into()),
            address: format!("http://{name}.pl").into(),
        }
    }

    fn names(list: &[Station]) -> Vec<String> {
        list.iter().map(Station::title).collect()
    }

    #[test]
    fn adding_changing_and_names() {
        let mut list = Vec::new();
        assert!(add(&mut list, station("a")));
        assert!(add(&mut list, station("b")));
        assert!(!add(&mut list, station("a")));

        // Without a name: the address, until the station says who it is.
        let nameless = Station {
            name: None,
            address: "http://c.pl/live".into(),
        };
        assert!(add(&mut list, nameless));
        assert_eq!(names(&list), ["a", "b", "c.pl/live"]);
        assert!(learn_name(
            &mut list,
            Path::new("http://c.pl/live"),
            "Radio C"
        ));
        assert!(!learn_name(&mut list, Path::new("http://a.pl"), "Radio A"));
        assert_eq!(names(&list), ["a", "b", "Radio C"]);

        // A new name, a new address, but never another station's.
        let mut b = station("b");
        b.name = Some("Be".into());
        assert!(change(&mut list, Path::new("http://b.pl"), b.clone()));
        b.address = "http://a.pl".into();
        assert!(!change(&mut list, Path::new("http://b.pl"), b.clone()));
        b.address = "http://b.com".into();
        assert!(change(&mut list, Path::new("http://b.pl"), b));
        assert_eq!(names(&list), ["a", "Be", "Radio C"]);
        assert_eq!(list[1].address, PathBuf::from("http://b.com"));

        let file = Entry::new(r"D:\a.mp3");
        assert_eq!(Station::from_entry(&file), None);
        assert_eq!(Station::from_entry(&list[1].entry()), Some(list[1].clone()));
    }

    #[test]
    fn moving_keeps_the_rest_in_order() {
        let moved = |chosen: &[&str], to| {
            let mut list: Vec<_> = ["a", "b", "c", "d"].map(station).into();
            let chosen = chosen.iter().map(|n| station(n).address).collect();
            move_to(&mut list, &chosen, to);
            names(&list).concat()
        };
        assert_eq!(moved(&["a"], 4), "bcda");
        assert_eq!(moved(&["d"], 0), "dabc");
        assert_eq!(moved(&["b"], 2), "abcd");
        assert_eq!(moved(&["a", "d"], 2), "badc");
        assert_eq!(moved(&["c"], 99), "abdc");
    }
}
