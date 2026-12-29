// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! The play queue (the current playlist, SPEC section 7) and the Winamp
//! button semantics on top of it (SPEC section 8). Pure logic: no audio, no UI.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::audio::is_address;
use crate::audio::remote::without_secrets;

/// "Previous" within this time goes to the previous track; later it
/// restarts the current one (SPEC section 8).
pub const PREV_RESTART_AFTER: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

/// Stable identity of a queue entry: survives removing and moving others
/// (positions do not), so the engine can say which track it is playing.
pub type EntryId = u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Assigned by the queue when the entry is added.
    pub id: EntryId,
    pub path: PathBuf,
    /// Missing or undecodable: shown greyed out, skipped without a message.
    pub unavailable: bool,
    /// From the file's tags, once known.
    pub title: Option<String>,
    pub artist: Option<String>,
    pub duration: Option<Duration>,
}

impl Entry {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            id: 0,
            path: path.into(),
            unavailable: false,
            title: None,
            artist: None,
            duration: None,
        }
    }

    /// "Artist – Title", or just the title; without tags the file name
    /// (SPEC section 4: never "unknown").
    pub fn display_title(&self) -> String {
        let title = self.title.clone().unwrap_or_else(|| self.fallback_title());
        match &self.artist {
            Some(a) => format!("{a} – {title}"),
            None => title,
        }
    }

    /// Title shown when the file has no tags: the file name without extension.
    /// Of a network address the part that says most.
    pub fn fallback_title(&self) -> String {
        if is_address(&self.path) {
            return address_title(&self.path.to_string_lossy());
        }
        self.path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// "http://a.pl/x/My%20song.mp3?key=1" is "My song", and a station's address
/// is itself, without what all addresses have.
fn address_title(address: &str) -> String {
    let address = without_secrets(address);
    let (_, rest) = address.split_once("://").unwrap_or(("", &address));
    let rest = rest.trim_end_matches('/');
    let file = rest.rsplit_once('/').map(|(_, f)| Path::new(f));
    match file {
        Some(f) if crate::library::is_audio(f) => {
            let name = f.file_stem().unwrap_or_default().to_string_lossy();
            crate::playlist::percent_decode(&name)
        }
        _ => rest.to_owned(),
    }
}

/// What "previous" should do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Previous {
    /// Back to 0:00 of the current track.
    Restart,
    /// Play this track.
    Track(usize),
}

#[derive(Debug, Default)]
pub struct Queue {
    entries: Vec<Entry>,
    current: Option<usize>,
    pub repeat: Repeat,
    shuffle_on: bool,
    /// Shuffled play order (indices into `entries`), used when `shuffle_on`.
    shuffled: Vec<usize>,
    rng: u64,
    next_id: EntryId,
}

impl Queue {
    pub fn new() -> Self {
        Self {
            rng: seed(),
            ..Self::default()
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn current(&self) -> Option<usize> {
        self.current
    }

    pub fn current_entry(&self) -> Option<&Entry> {
        self.current.map(|i| &self.entries[i])
    }

    pub fn index_of(&self, id: EntryId) -> Option<usize> {
        self.entries.iter().position(|e| e.id == id)
    }

    /// Every entry's position, for looking up many at once.
    pub fn index_by_id(&self) -> HashMap<EntryId, usize> {
        let ids = self.entries.iter().enumerate();
        ids.map(|(i, e)| (e.id, i)).collect()
    }

    /// Positions of the given entries, in list order.
    pub fn indices_of(&self, ids: &HashSet<EntryId>) -> Vec<usize> {
        (0..self.entries.len())
            .filter(|&i| ids.contains(&self.entries[i].id))
            .collect()
    }

    pub fn entry_mut(&mut self, index: usize) -> Option<&mut Entry> {
        self.entries.get_mut(index)
    }

    fn assign_id(&mut self, mut entry: Entry) -> Entry {
        self.next_id += 1;
        entry.id = self.next_id;
        entry
    }

    pub fn set_current(&mut self, index: Option<usize>) {
        self.current = index.filter(|&i| i < self.entries.len());
    }

    pub fn set_unavailable(&mut self, index: usize, unavailable: bool) {
        if let Some(e) = self.entries.get_mut(index) {
            e.unavailable = unavailable;
        }
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle_on
    }

    /// Turns shuffle on or off. A new random order starts with the current
    /// track, so turning shuffle on never jumps.
    pub fn set_shuffle(&mut self, on: bool) {
        self.shuffle_on = on;
        self.shuffled.clear();
        if !on || self.entries.is_empty() {
            return;
        }
        let mut order: Vec<usize> = (0..self.entries.len()).collect();
        // Fisher-Yates
        for i in (1..order.len()).rev() {
            let j = (self.next_random() % (i as u64 + 1)) as usize;
            order.swap(i, j);
        }
        if let Some(cur) = self.current
            && let Some(p) = order.iter().position(|&i| i == cur)
        {
            order.remove(p);
            order.insert(0, cur);
        }
        self.shuffled = order;
    }

    /// The shuffled play order, when shuffle is on (for saving).
    pub fn shuffle_order(&self) -> Option<Vec<usize>> {
        self.shuffle_on.then(|| self.shuffled.clone())
    }

    /// Turns shuffle on with a saved order. An order that does not match the
    /// queue (edited playlist file, say) is replaced by a fresh one.
    pub fn restore_shuffle(&mut self, order: Vec<usize>) {
        let mut sorted = order.clone();
        sorted.sort_unstable();
        if sorted.iter().copied().eq(0..self.entries.len()) {
            self.shuffle_on = true;
            self.shuffled = order;
        } else {
            self.set_shuffle(true);
        }
    }

    /// Adds entries at the end. When shuffled: at random among the tracks
    /// still to come, which keep their own order.
    pub fn push(&mut self, entries: impl IntoIterator<Item = Entry>) {
        let first = self.entries.len();
        for e in entries {
            let e = self.assign_id(e);
            self.entries.push(e);
        }
        if !self.shuffle_on {
            return;
        }
        let from = self.order_position(self.current).map_or(0, |p| p + 1);
        let mut old = self.shuffled.split_off(from).into_iter();
        let mut new: Vec<usize> = (first..self.entries.len()).collect();
        while old.len() + new.len() > 0 {
            let pick = (self.next_random() % (old.len() + new.len()) as u64) as usize;
            let next = if pick < new.len() {
                new.swap_remove(pick)
            } else {
                old.next().expect("an old track is left")
            };
            self.shuffled.push(next);
        }
    }

    /// Inserts entries right after the current track ("Play next").
    pub fn insert_next(&mut self, entries: impl IntoIterator<Item = Entry>) {
        self.insert(self.current.map_or(self.entries.len(), |c| c + 1), entries);
    }

    /// Inserts entries at a position (dropped into the playlist). When
    /// shuffled, they play right after the current track, in this order.
    pub fn insert(&mut self, at: usize, entries: impl IntoIterator<Item = Entry>) {
        let at = at.min(self.entries.len());
        let new: Vec<Entry> = entries.into_iter().map(|e| self.assign_id(e)).collect();
        let n = new.len();
        self.entries.splice(at..at, new);
        if let Some(c) = self.current.as_mut()
            && *c >= at
        {
            *c += n;
        }
        if self.shuffle_on {
            for i in &mut self.shuffled {
                if *i >= at {
                    *i += n;
                }
            }
            let p = self.order_position(self.current).map_or(0, |p| p + 1);
            self.shuffled.splice(p..p, at..at + n);
        }
    }

    /// Removes one entry. Removing the current one leaves no current track.
    pub fn remove(&mut self, index: usize) {
        if index >= self.entries.len() {
            return;
        }
        self.entries.remove(index);
        self.current = match self.current {
            Some(c) if c == index => None,
            Some(c) if c > index => Some(c - 1),
            other => other,
        };
        if !self.shuffled.is_empty() {
            self.shuffled.retain(|&i| i != index);
            for i in &mut self.shuffled {
                if *i > index {
                    *i -= 1;
                }
            }
        }
    }

    /// Moves an entry (drag and drop in the playlist). The play order in
    /// shuffle mode is not affected, only the indices are kept in step.
    pub fn move_entry(&mut self, from: usize, to: usize) {
        if from >= self.entries.len() || to >= self.entries.len() || from == to {
            return;
        }
        let e = self.entries.remove(from);
        self.entries.insert(to, e);
        let remap = |i: usize| {
            if i == from {
                to
            } else if from < to && i > from && i <= to {
                i - 1
            } else if to < from && i >= to && i < from {
                i + 1
            } else {
                i
            }
        };
        self.current = self.current.map(remap);
        for i in &mut self.shuffled {
            *i = remap(*i);
        }
    }

    /// Removes several entries (any order, duplicates ignored).
    pub fn remove_many(&mut self, indices: &[usize]) {
        let mut keep = vec![true; self.entries.len()];
        for &i in indices {
            if let Some(k) = keep.get_mut(i) {
                *k = false;
            }
        }
        // Where the entries that stay end up.
        let mut left = 0;
        let new_position: Vec<Option<usize>> = keep
            .iter()
            .map(|&k| {
                left += usize::from(k);
                k.then(|| left - 1)
            })
            .collect();
        let mut stays = keep.iter();
        self.entries.retain(|_| *stays.next().unwrap());
        self.current = self.current.and_then(|c| new_position[c]);
        self.shuffled = self
            .shuffled
            .iter()
            .filter_map(|&i| new_position[i])
            .collect();
    }

    /// Moves entries together, in list order, to insertion slot `slot`
    /// (0..=len, "before entry `slot`", counted before the move): dragging a
    /// selection in the playlist. The current track and the shuffled order
    /// follow their entries.
    pub fn move_block(&mut self, indices: &[usize], slot: usize) {
        let len = self.entries.len();
        let mut block: Vec<usize> = indices.iter().copied().filter(|&i| i < len).collect();
        block.sort_unstable();
        block.dedup();
        if block.is_empty() {
            return;
        }
        let slot = slot.min(len);
        let rest: Vec<usize> = (0..len)
            .filter(|i| block.binary_search(i).is_err())
            .collect();
        let at = slot - block.iter().filter(|&&i| i < slot).count();
        let order: Vec<usize> = rest[..at]
            .iter()
            .chain(&block)
            .chain(&rest[at..])
            .copied()
            .collect();
        self.reorder(&order);
    }

    /// New list order: `order[new position] = old position`.
    fn reorder(&mut self, order: &[usize]) {
        let mut new_position = vec![0; order.len()];
        for (new, &old) in order.iter().enumerate() {
            new_position[old] = new;
        }
        let mut old: Vec<Option<Entry>> = std::mem::take(&mut self.entries)
            .into_iter()
            .map(Some)
            .collect();
        self.entries = order.iter().filter_map(|&o| old[o].take()).collect();
        self.current = self.current.map(|c| new_position[c]);
        for i in &mut self.shuffled {
            *i = new_position[*i];
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.shuffled.clear();
        self.current = None;
    }

    // --- Navigation -------------------------------------------------------

    /// The play order: shuffled, or simply the list order.
    fn order(&self) -> Vec<usize> {
        if self.shuffled.is_empty() {
            (0..self.entries.len()).collect()
        } else {
            self.shuffled.clone()
        }
    }

    fn order_position(&self, index: Option<usize>) -> Option<usize> {
        let index = index?;
        if self.shuffled.is_empty() {
            Some(index)
        } else {
            self.shuffled.iter().position(|&i| i == index)
        }
    }

    /// First available entry going forward in play order from `start`
    /// (an order position, inclusive), wrapping around if `wrap`.
    fn find_forward(&self, start: usize, wrap: bool) -> Option<usize> {
        let order = self.order();
        let n = order.len();
        let steps = if wrap { n } else { n.saturating_sub(start) };
        (0..steps)
            .map(|k| order[(start + k) % n.max(1)])
            .find(|&i| !self.entries[i].unavailable)
    }

    /// First available entry going backward in play order from `start`
    /// (inclusive), wrapping around if `wrap`.
    fn find_backward(&self, start: usize, wrap: bool) -> Option<usize> {
        let order = self.order();
        let n = order.len();
        let steps = if wrap { n } else { start + 1 };
        (0..steps)
            .map(|k| order[(start + n - k % n.max(1)) % n.max(1)])
            .find(|&i| !self.entries[i].unavailable)
    }

    /// Track to play when the current one ends by itself.
    pub fn after_end(&self) -> Option<usize> {
        match self.current {
            Some(c) => self.after_end_from(c),
            None => self.find_forward(0, false),
        }
    }

    /// Track to play when entry `index` ends by itself (the decoder asks
    /// this ahead of time, while `index` is still being heard).
    pub fn after_end_from(&self, index: usize) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        let Some(p) = self.order_position(Some(index)) else {
            return self.find_forward(0, false);
        };
        match self.repeat {
            Repeat::One => Some(index).filter(|&c| !self.entries[c].unavailable),
            Repeat::All => self.find_forward(p + 1, true),
            Repeat::Off => self.find_forward(p + 1, false),
        }
    }

    /// Track for the "next" button: the following one in play order; past
    /// the end it wraps only with repeat on.
    pub fn next(&self) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        let Some(p) = self.order_position(self.current) else {
            return self.find_forward(0, false);
        };
        let wrap = self.repeat != Repeat::Off;
        self.find_forward(p + 1, wrap)
    }

    /// "Previous" at playback `position` of the current track (SPEC section 8).
    pub fn previous(&self, position: Duration) -> Previous {
        if position > PREV_RESTART_AFTER {
            return Previous::Restart;
        }
        let Some(p) = self.order_position(self.current) else {
            return Previous::Restart;
        };
        if p > 0
            && let Some(i) = self.find_backward(p - 1, false)
        {
            return Previous::Track(i);
        }
        // At the start of the order.
        if self.repeat == Repeat::All
            && let Some(i) = self.find_backward(self.entries.len() - 1, false)
            && Some(i) != self.current
        {
            return Previous::Track(i);
        }
        Previous::Restart
    }

    fn next_random(&mut self) -> u64 {
        // xorshift64*: plenty for shuffling a playlist.
        let mut x = self.rng.max(1);
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

fn seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue(n: usize) -> Queue {
        let mut q = Queue::new();
        q.push((0..n).map(|i| Entry::new(format!("{i}.mp3"))));
        q
    }

    const EARLY: Duration = Duration::from_secs(2);
    const LATE: Duration = Duration::from_secs(30);

    // The five cases of SPEC section 8.

    #[test]
    fn prev_case1_after_5s_restarts() {
        let mut q = queue(3);
        q.set_current(Some(1));
        assert_eq!(q.previous(LATE), Previous::Restart);
    }

    #[test]
    fn prev_case2_within_5s_goes_back() {
        let mut q = queue(3);
        q.set_current(Some(1));
        assert_eq!(q.previous(EARLY), Previous::Track(0));
    }

    #[test]
    fn prev_case3_first_track_repeat_off_restarts() {
        let mut q = queue(3);
        q.set_current(Some(0));
        assert_eq!(q.previous(EARLY), Previous::Restart);
    }

    #[test]
    fn prev_case4_first_track_repeat_all_goes_to_last() {
        let mut q = queue(3);
        q.repeat = Repeat::All;
        q.set_current(Some(0));
        assert_eq!(q.previous(EARLY), Previous::Track(2));
    }

    #[test]
    fn prev_case5_shuffle_goes_back_in_shuffled_order() {
        let mut q = queue(20);
        q.set_current(Some(7));
        q.set_shuffle(true);
        // Walk forward three tracks in shuffled order...
        let mut visited = vec![7];
        for _ in 0..3 {
            let n = q.next().unwrap();
            q.set_current(Some(n));
            visited.push(n);
        }
        // ...and back again: the same tracks, not neighbours in the list.
        for expected in visited.iter().rev().skip(1) {
            match q.previous(EARLY) {
                Previous::Track(i) => {
                    assert_eq!(i, *expected);
                    q.set_current(Some(i));
                }
                other => panic!("expected a track, got {other:?}"),
            }
        }
        assert_eq!(q.current(), Some(7), "shuffle starts at the current track");
    }

    // Other navigation.

    #[test]
    fn after_end_follows_repeat_mode() {
        let mut q = queue(3);
        q.set_current(Some(2));
        assert_eq!(q.after_end(), None, "repeat off: stop after the last");
        q.repeat = Repeat::All;
        assert_eq!(q.after_end(), Some(0));
        q.repeat = Repeat::One;
        assert_eq!(q.after_end(), Some(2));
        q.set_current(Some(0));
        q.repeat = Repeat::Off;
        assert_eq!(q.after_end(), Some(1));
    }

    #[test]
    fn next_skips_unavailable_entries() {
        let mut q = queue(4);
        q.set_current(Some(0));
        q.set_unavailable(1, true);
        q.set_unavailable(2, true);
        assert_eq!(q.next(), Some(3));
        assert_eq!(q.after_end(), Some(3));
        q.set_current(Some(3));
        assert_eq!(q.previous(EARLY), Previous::Track(0));
    }

    #[test]
    fn repeat_one_next_button_still_moves_on() {
        let mut q = queue(3);
        q.repeat = Repeat::One;
        q.set_current(Some(2));
        assert_eq!(q.next(), Some(0), "repeat one wraps like repeat all");
    }

    #[test]
    fn remove_and_move_keep_current_in_step() {
        let mut q = queue(5);
        q.set_current(Some(3));
        q.remove(1);
        assert_eq!(q.current(), Some(2));
        assert_eq!(q.entries()[2].path, PathBuf::from("3.mp3"));
        q.move_entry(2, 0);
        assert_eq!(q.current(), Some(0));
        assert_eq!(q.entries()[0].path, PathBuf::from("3.mp3"));
        q.remove(0);
        assert_eq!(q.current(), None, "removing the current track");
    }

    fn names(q: &Queue) -> String {
        q.entries()
            .iter()
            .map(|e| e.fallback_title())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn a_selection_moves_as_one_block() {
        let mut q = queue(6);
        q.set_current(Some(4));
        // Rows 1 and 4 dropped before row 3.
        q.move_block(&[4, 1], 3);
        assert_eq!(names(&q), "0 2 1 4 3 5");
        assert_eq!(q.current(), Some(3), "the current track follows its entry");
        // To the very end, and to the very start.
        q.move_block(&[0, 1], 6);
        assert_eq!(names(&q), "1 4 3 5 0 2");
        q.move_block(&[5], 0);
        assert_eq!(names(&q), "2 1 4 3 5 0");
        // Dropped inside itself: nothing changes.
        q.move_block(&[1, 2], 2);
        assert_eq!(names(&q), "2 1 4 3 5 0");
    }

    #[test]
    fn shuffled_order_follows_moved_and_removed_entries() {
        let mut q = queue(5);
        q.set_shuffle(true);
        let before: Vec<String> = q
            .order()
            .iter()
            .map(|&i| q.entries()[i].fallback_title())
            .collect();
        q.move_block(&[0, 3], 5);
        let after: Vec<String> = q
            .order()
            .iter()
            .map(|&i| q.entries()[i].fallback_title())
            .collect();
        assert_eq!(before, after, "moving does not change the play order");
        q.remove_many(&[4, 0, 4]);
        assert_eq!(q.len(), 3);
        let mut sorted = q.order();
        sorted.sort_unstable();
        assert_eq!(sorted, [0, 1, 2]);
    }

    #[test]
    fn a_block_played_next_keeps_its_order_when_shuffled() {
        let mut q = queue(6);
        q.set_current(Some(2));
        q.set_shuffle(true);
        q.insert_next(["a", "b", "c"].map(|n| Entry::new(format!("{n}.mp3"))));
        assert_eq!(names(&q), "0 1 2 a b c 3 4 5");
        for expected in ["a", "b", "c"] {
            let n = q.next().unwrap();
            q.set_current(Some(n));
            assert_eq!(q.current_entry().unwrap().fallback_title(), expected);
        }
        let mut order = q.order();
        order.sort_unstable();
        assert_eq!(order, (0..9).collect::<Vec<_>>());
    }

    #[test]
    fn tracks_added_to_a_shuffled_queue_never_land_in_the_past() {
        let mut q = queue(8);
        q.set_shuffle(true);
        let order = q.order();
        q.set_current(Some(order[3]));
        q.push((0..50).map(|i| Entry::new(format!("n{i}.mp3"))));
        let after = q.order();
        assert_eq!(after[..4], order[..4], "what has been played stays");
        let old: Vec<usize> = after.iter().copied().filter(|&i| i < 8).collect();
        assert_eq!(old, order, "the old tracks keep their order");
        assert_ne!(
            after[4..],
            [&order[4..], &(8..58).collect::<Vec<_>>()].concat()
        );
        let mut all = after;
        all.sort_unstable();
        assert_eq!(all, (0..58).collect::<Vec<_>>());
    }

    #[test]
    fn huge_selections_are_handled_at_once() {
        let many = || (0..40_000).map(|i| Entry::new(format!("m{i}.mp3")));
        let start = std::time::Instant::now();
        let mut q = queue(10);
        q.set_current(Some(5));
        q.set_shuffle(true);
        q.push(many());
        q.insert(3, many());
        q.insert_next(many());
        let ids: HashSet<EntryId> = q.entries().iter().skip(3).map(|e| e.id).collect();
        let at = q.indices_of(&ids);
        q.remove_many(&at);
        assert_eq!(names(&q), "0 1 2");
        // Minutes when done one by one; a fraction of a second at once.
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn insert_next_goes_right_after_current() {
        let mut q = queue(3);
        q.set_current(Some(0));
        q.insert_next([Entry::new("x.mp3")]);
        assert_eq!(q.entries()[1].path, PathBuf::from("x.mp3"));
        assert_eq!(q.next(), Some(1));
    }

    #[test]
    fn shuffled_order_is_a_permutation_and_survives_edits() {
        let mut q = queue(10);
        q.set_current(Some(4));
        q.set_shuffle(true);
        q.push([Entry::new("new.mp3")]);
        q.remove(0);
        let mut seen = q.order();
        seen.sort();
        assert_eq!(seen, (0..q.len()).collect::<Vec<_>>());
    }

    #[test]
    fn ids_are_unique_and_survive_edits() {
        let mut q = queue(3);
        let id = q.entries()[2].id;
        q.remove(0);
        assert_eq!(q.index_of(id), Some(1));
        q.set_current(Some(0));
        q.insert_next([Entry::new("x.mp3")]);
        assert_eq!(q.index_of(id), Some(2));
        let mut ids: Vec<_> = q.entries().iter().map(|e| e.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), q.len());
    }

    #[test]
    fn saved_shuffle_order_comes_back_and_previous_retraces_it() {
        let mut q = queue(12);
        q.set_current(Some(5));
        q.set_shuffle(true);
        let n1 = q.next().unwrap();
        q.set_current(Some(n1));
        let order = q.shuffle_order().unwrap();

        // "Restart": a new queue with the same entries and the saved order.
        let mut r = queue(12);
        r.restore_shuffle(order.clone());
        r.set_current(Some(n1));
        assert_eq!(r.shuffle_order().unwrap(), order);
        assert_eq!(r.previous(EARLY), Previous::Track(5));

        // An order that does not fit the queue is replaced, not trusted.
        let mut bad = queue(3);
        bad.restore_shuffle(vec![0, 7, 1]);
        let mut o = bad.shuffle_order().unwrap();
        o.sort();
        assert_eq!(o, vec![0, 1, 2]);
    }

    #[test]
    fn display_title_never_says_unknown() {
        let mut e = Entry::new("D:/x/utwor_bez_tagow.wav");
        assert_eq!(e.display_title(), "utwor_bez_tagow");
        e.title = Some("Tytuł".into());
        assert_eq!(e.display_title(), "Tytuł");
        e.artist = Some("Xan & Claude".into());
        assert_eq!(e.display_title(), "Xan & Claude – Tytuł");
    }

    #[test]
    fn fallback_title_is_the_file_name_without_extension() {
        let e = Entry::new("C:/muzyka/Nowy utwór (Xan & Claude).wav");
        assert_eq!(e.fallback_title(), "Nowy utwór (Xan & Claude)");
    }
}
