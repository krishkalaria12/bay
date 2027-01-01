//! File icons are shared by kind only after the host has ruled out a file-specific icon.
//! A single reader drains requests in batches so redraws can't duplicate outstanding work.

use std::collections::{HashMap, HashSet, VecDeque};

const ICONS: usize = 256;
const PATHS: usize = 2048;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Key {
    Path(String),
    Extension(String),
}

impl Key {
    pub fn for_path(path: &str, ordinary: bool) -> Self {
        if ordinary
            && let Some(ext) = std::path::Path::new(path)
                .extension()
                .and_then(|s| s.to_str())
            && !ext.is_empty()
        {
            return Self::Extension(ext.to_ascii_lowercase());
        }
        Self::Path(path.to_owned())
    }
}

pub struct Cache<V> {
    // Many paths can refer to a single image. Keep the inexpensive classifications
    // separately so normal scrolling doesn't repeat file metadata requests.
    paths: HashMap<String, Key>,
    order: VecDeque<String>,
    images: HashMap<Key, (Option<V>, u64)>,
    clock: u64,
    pending: HashSet<String>,
    queue: VecDeque<String>,
    batch: usize,
    running: bool,
}

impl<V> Default for Cache<V> {
    fn default() -> Self {
        Self {
            paths: HashMap::new(),
            order: VecDeque::new(),
            images: HashMap::new(),
            clock: 0,
            pending: HashSet::new(),
            queue: VecDeque::new(),
            batch: 0,
            running: false,
        }
    }
}

impl<V> Cache<V> {
    /// An answer (including a remembered miss) and whether to start the reader.
    pub fn ask(&mut self, path: &str) -> (Option<&V>, bool) {
        if let Some(key) = self.paths.get(path)
            && let Some((icon, used)) = self.images.get_mut(key)
        {
            self.clock += 1;
            *used = self.clock;
            return (icon.as_ref(), false);
        }
        if self.pending.len() >= PATHS || self.pending.contains(path) {
            return (None, false);
        }
        self.pending.insert(path.to_owned());
        self.queue.push_back(path.to_owned());
        (None, !std::mem::replace(&mut self.running, true))
    }

    pub fn next_batch(&mut self) -> Vec<String> {
        // Keep paths pending through classification *and* extraction.
        for path in self.queue.drain(..self.batch) {
            self.pending.remove(&path);
        }
        self.batch = self.queue.len().min(ICONS);
        self.running = self.batch > 0;
        self.queue.iter().take(self.batch).cloned().collect()
    }

    /// Only one batch can be in flight. Request a given kind once, even when
    /// many paths in this batch are new.
    pub fn resolve(&mut self, paths: Vec<(String, Key)>) -> Vec<Key> {
        let mut needed = HashSet::new();
        for (path, key) in paths {
            if !self.paths.contains_key(&path) {
                if self.order.len() == PATHS
                    && let Some(old) = self.order.pop_front()
                {
                    self.paths.remove(&old);
                }
                self.order.push_back(path.clone());
            }
            if let Some((_, used)) = self.images.get_mut(&key) {
                self.clock += 1;
                *used = self.clock;
            } else {
                needed.insert(key.clone());
            }
            self.paths.insert(path, key);
        }
        needed.into_iter().collect()
    }

    /// Return the evicted image to its owner for release from GPUI.
    pub fn insert(&mut self, key: Key, image: Option<V>) -> Option<V> {
        self.clock += 1;
        let old = self.images.insert(key, (image, self.clock));
        if self.images.len() > ICONS {
            let oldest = self.images.iter().min_by_key(|(_, (_, at))| *at)?.0.clone();
            return self.images.remove(&oldest)?.0;
        }
        old?.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batches_share_types_but_keep_custom_icons_and_misses_separate() {
        let mut cache = Cache::default();
        for i in 0..300 {
            let path = format!("{i}.{}", if i % 2 == 0 { "pdf" } else { "PDF" });
            assert_eq!(cache.ask(&path), (None, i == 0));
            assert_eq!(cache.ask(&path), (None, false));
        }
        let mut reads = 0;
        loop {
            let paths = cache.next_batch();
            if paths.is_empty() {
                break;
            }
            let keys = cache.resolve(
                paths
                    .into_iter()
                    .map(|p| (p.clone(), Key::for_path(&p, true)))
                    .collect(),
            );
            assert!(!cache.ask("0.pdf").1);
            reads += keys.len();
            for key in keys {
                assert_eq!(cache.insert(key, Some(1)), None);
            }
        }
        assert_eq!(reads, 1);
        assert_eq!(cache.ask("299.PDF"), (Some(&1), false));
        assert_eq!(cache.ask("custom.pdf"), (None, true));
        let paths = cache.next_batch();
        let key = Key::for_path(&paths[0], false);
        assert_eq!(
            cache.resolve(vec![(paths[0].clone(), key.clone())]),
            std::slice::from_ref(&key)
        );
        cache.insert(key, None);
        assert!(cache.next_batch().is_empty());
        assert_eq!(cache.ask("custom.pdf"), (None, false));
        assert_eq!(cache.ask("0.pdf"), (Some(&1), false));
    }

    #[test]
    fn evicts_one_cold_image_and_hands_it_back_once() {
        let mut cache = Cache::default();
        let key = |i: usize| Key::Path(format!("{i}.app"));
        for i in 0..ICONS {
            cache.resolve(vec![(format!("{i}.app"), key(i))]);
            assert_eq!(cache.insert(key(i), Some(i)), None);
        }
        assert_eq!(cache.ask("0.app"), (Some(&0), false));
        for i in ICONS..300 {
            assert_eq!(cache.insert(key(i), Some(i)), Some(i - ICONS + 1));
            assert_eq!(cache.images.len(), ICONS);
        }
        assert_eq!(cache.ask("0.app"), (Some(&0), false));
        assert_eq!(cache.ask("1.app"), (None, true));
    }
}
