//! Icons by profile and address, read without building a key, and bounded: past `cap` entries, the ones not read since
//! the last sweep are let go (and handed back, so their decoded images can be released too).

use std::cell::Cell;
use std::collections::HashMap;

struct Slot<V> {
    value: V,
    read: Cell<bool>,
    stale: bool,
}

pub struct IconCache<V> {
    by_profile: HashMap<String, HashMap<String, Slot<V>>>,
    /// One request per key. A change during the request makes its answer obsolete.
    pending: HashMap<(String, String), bool>,
    len: usize,
    cap: usize,
}

impl<V> IconCache<V> {
    pub fn new(cap: usize) -> Self {
        Self {
            by_profile: HashMap::new(),
            pending: HashMap::new(),
            len: 0,
            cap,
        }
    }

    /// Fast read-only cache lookup for render paths: returns `Some(&V)` when a fresh
    /// entry is already cached, marking it read without requiring `&mut self`.
    pub fn peek(&self, profile: &str, url: &str) -> Option<&V> {
        let slot = self.by_profile.get(profile)?.get(url)?;
        if slot.stale {
            return None;
        }
        slot.read.set(true);
        Some(&slot.value)
    }

    /// The last answer and whether the caller should ask Chrome. Keep drawing a known
    /// icon while refreshing it, even when several rows ask for the same address.
    pub fn lookup(&mut self, profile: &str, url: &str) -> (Option<&V>, bool) {
        let slot = self
            .by_profile
            .get_mut(profile)
            .and_then(|slots| slots.get_mut(url));
        let refresh = slot.as_ref().is_none_or(|s| s.stale);
        let ask = if refresh
            && let std::collections::hash_map::Entry::Vacant(entry) =
                self.pending.entry((profile.to_owned(), url.to_owned()))
        {
            entry.insert(false);
            true
        } else {
            false
        };
        let value = slot.map(|slot| {
            slot.read.set(true);
            &slot.value
        });
        (value, ask)
    }

    /// Chrome can store the favicon after a lookup starts, but before the miss arrives.
    pub fn changed(&mut self, profile: &str, url: &str) {
        if let Some(slot) = self
            .by_profile
            .get_mut(profile)
            .and_then(|slots| slots.get_mut(url))
        {
            slot.stale = true;
        }
        self.invalidate_pending(profile, url);
    }

    fn invalidate_pending(&mut self, profile: &str, url: &str) {
        if let Some(stale) = self.pending.get_mut(&(profile.to_owned(), url.to_owned())) {
            *stale = true;
        }
    }

    pub fn is_pending(&self, profile: &str, url: &str) -> bool {
        self.pending
            .contains_key(&(profile.to_owned(), url.to_owned()))
    }

    /// A superseded reply leaves the next draw free to ask again.
    pub fn finish(&mut self, profile: &str, url: &str) -> bool {
        self.pending.remove(&(profile.to_owned(), url.to_owned())) == Some(false)
    }

    /// Keeps `value` for `url` in `profile`; what a sweep let go comes back.
    pub fn insert(&mut self, profile: &str, url: &str, value: V) -> Vec<V> {
        let slots = self.by_profile.entry(profile.to_owned()).or_default();
        let slot = Slot {
            value,
            read: Cell::new(true),
            stale: false,
        };
        let mut gone = Vec::new();
        match slots.insert(url.to_owned(), slot) {
            Some(old) => gone.push(old.value),
            None => self.len += 1,
        }
        if self.len > self.cap {
            gone.extend(self.sweep());
        }
        gone
    }

    /// Forgets `url` in `profile`, so the next read asks again; what it held comes back.
    pub fn remove(&mut self, profile: &str, url: &str) -> Option<V> {
        self.invalidate_pending(profile, url);
        let slots = self.by_profile.get_mut(profile)?;
        let slot = slots.remove(url)?;
        if slots.is_empty() {
            self.by_profile.remove(profile);
        }
        self.len -= 1;
        Some(slot.value)
    }

    /// Forgets every entry of `profile`; what they held comes back.
    pub fn remove_profile(&mut self, profile: &str) -> Vec<V> {
        for ((owner, _), stale) in &mut self.pending {
            if owner == profile {
                *stale = true;
            }
        }
        let gone: Vec<V> = self
            .by_profile
            .remove(profile)
            .map(|slots| slots.into_values().map(|slot| slot.value).collect())
            .unwrap_or_default();
        self.len -= gone.len();
        gone
    }

    /// Lets go of what wasn't read since the last sweep; the rest starts unread again.
    fn sweep(&mut self) -> Vec<V> {
        let mut gone = Vec::new();
        for slots in self.by_profile.values_mut() {
            gone.extend(
                slots
                    .extract_if(|_, slot| !slot.read.get())
                    .map(|(_, slot)| slot.value),
            );
            for slot in slots.values() {
                slot.read.set(false);
            }
        }
        self.by_profile.retain(|_, slots| !slots.is_empty());
        self.len -= gone.len();
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_keeps_the_last_icon_and_coalesces_lookups_until_a_fresh_answer() {
        let mut cache = IconCache::new(8);
        cache.insert("", "page", Some(1));
        cache.changed("", "page");
        assert_eq!(cache.lookup("", "page"), (Some(&Some(1)), true));
        assert_eq!(cache.lookup("", "page"), (Some(&Some(1)), false));
        cache.changed("", "page");
        assert!(!cache.finish("", "page"));
        assert_eq!(cache.lookup("", "page"), (Some(&Some(1)), true));
        assert!(cache.finish("", "page"));
        cache.insert("", "page", None);
        assert_eq!(cache.lookup("", "page"), (Some(&None), false));
    }

    #[test]
    fn a_change_during_the_first_lookup_prevents_a_permanent_miss() {
        let mut cache = IconCache::<u8>::new(8);
        assert_eq!(cache.lookup("", "page"), (None, true));
        assert!(cache.is_pending("", "page"));
        assert!(!cache.is_pending("work", "page"));
        assert_eq!(cache.lookup("work", "page"), (None, true));
        cache.changed("", "page");
        assert!(!cache.finish("", "page"));
        assert!(!cache.is_pending("", "page"));
        assert!(cache.is_pending("work", "page"));
        assert!(cache.finish("work", "page"));
        assert!(!cache.is_pending("work", "page"));
        assert_eq!(cache.lookup("", "page"), (None, true));
    }

    #[test]
    fn deleting_history_drops_stale_icons_and_outstanding_answers() {
        let mut cache = IconCache::new(8);
        for url in ["a", "b"] {
            cache.insert("", url, 1);
            cache.changed("", url);
            assert!(cache.lookup("", url).1);
        }
        assert_eq!(cache.remove("", "a"), Some(1));
        assert_eq!(cache.remove_profile(""), vec![1]);
        for url in ["a", "b"] {
            assert!(!cache.finish("", url));
            assert_eq!(cache.lookup("", url), (None, true));
        }
    }

    #[test]
    fn reads_by_profile_and_address() {
        let mut cache = IconCache::new(8);
        assert!(cache.insert("", "https://a/", 1).is_empty());
        assert!(cache.insert("work", "https://a/", 2).is_empty());
        assert_eq!(cache.lookup("", "https://a/").0, Some(&1));
        assert_eq!(cache.lookup("work", "https://a/").0, Some(&2));
        assert_eq!(cache.lookup("work", "https://b/").0, None);
        assert_eq!(cache.insert("", "https://a/", 3), vec![1]);
        assert_eq!(cache.len, 2);
    }

    #[test]
    fn forgets_an_entry_or_a_whole_profile() {
        let mut cache = IconCache::new(8);
        cache.insert("", "a", 1);
        cache.insert("", "b", 2);
        cache.insert("work", "a", 3);
        assert_eq!(cache.remove("", "a"), Some(1));
        assert_eq!(cache.remove("", "a"), None);
        assert_eq!(cache.lookup("", "a").0, None);
        assert_eq!(cache.remove_profile("work"), vec![3]);
        assert_eq!(cache.lookup("work", "a").0, None);
        assert_eq!(cache.lookup("", "b").0, Some(&2));
        assert_eq!(cache.len, 1);
    }

    #[test]
    fn past_its_cap_it_lets_go_of_what_was_not_read() {
        let mut cache = IconCache::new(3);
        for (i, url) in ["a", "b", "c"].into_iter().enumerate() {
            cache.insert("", url, i);
        }
        // The fourth sweeps: all were just put in (read), so all stay, now unread.
        assert!(cache.insert("", "d", 3).is_empty());
        assert_eq!(cache.len, 4);
        cache.lookup("", "b");
        let mut gone = cache.insert("", "e", 4);
        gone.sort();
        assert_eq!(gone, vec![0, 2, 3]);
        assert_eq!(cache.lookup("", "b").0, Some(&1));
        assert_eq!(cache.lookup("", "e").0, Some(&4));
        assert_eq!(cache.len, 2);
    }
}
