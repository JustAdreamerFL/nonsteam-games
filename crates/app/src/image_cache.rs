//! Small byte-budgeted LRU cache used for decoded images.
//!
//! The cache is intentionally independent from GTK so its eviction policy can
//! be unit tested without a display server. A single item larger than the
//! budget is never cached.

use std::collections::{HashMap, VecDeque};

pub struct ByteLru<T> {
    budget: usize,
    used: usize,
    entries: HashMap<String, (T, usize)>,
    order: VecDeque<String>,
}

impl<T> ByteLru<T> {
    pub fn new(budget: usize) -> Self {
        Self {
            budget,
            used: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    #[cfg(test)]
    pub fn budget(&self) -> usize {
        self.budget
    }

    #[cfg(test)]
    pub fn used(&self) -> usize {
        self.used
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn get(&mut self, key: &str) -> Option<&T> {
        if !self.entries.contains_key(key) {
            return None;
        }
        self.touch(key);
        self.entries.get(key).map(|(value, _)| value)
    }

    /// Insert a value with its estimated byte size. Returns the evicted items
    /// so the caller can release non-Rust resources if needed.
    pub fn insert(&mut self, key: String, value: T, bytes: usize) -> Vec<(String, T)> {
        if bytes > self.budget {
            return Vec::new();
        }
        let mut evicted = Vec::new();
        if let Some((old, old_bytes)) = self.entries.remove(&key) {
            self.used = self.used.saturating_sub(old_bytes);
            evicted.push((key.clone(), old));
        }
        self.order.retain(|item| item != &key);
        self.entries.insert(key.clone(), (value, bytes));
        self.used = self.used.saturating_add(bytes);
        self.order.push_back(key);
        while self.used > self.budget {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some((value, old_bytes)) = self.entries.remove(&oldest) {
                self.used = self.used.saturating_sub(old_bytes);
                evicted.push((oldest, value));
            }
        }
        evicted
    }

    fn touch(&mut self, key: &str) {
        self.order.retain(|item| item != key);
        self.order.push_back(key.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::ByteLru;

    #[test]
    fn evicts_least_recently_used() {
        let mut cache = ByteLru::new(10);
        cache.insert("a".into(), 1, 4);
        cache.insert("b".into(), 2, 4);
        assert_eq!(cache.get("a"), Some(&1));
        cache.insert("c".into(), 3, 4);
        assert_eq!(cache.get("b"), None);
        assert_eq!(cache.get("a"), Some(&1));
        assert_eq!(cache.get("c"), Some(&3));
    }

    #[test]
    fn never_exceeds_budget() {
        let mut cache = ByteLru::new(10);
        cache.insert("a".into(), 1, 6);
        cache.insert("b".into(), 2, 6);
        assert!(cache.used() <= cache.budget());
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn oversized_item_is_not_cached() {
        let mut cache = ByteLru::new(10);
        cache.insert("huge".into(), 1, 11);
        assert_eq!(cache.len(), 0);
        assert_eq!(cache.get("huge"), None);
    }

    #[test]
    fn replacing_key_updates_size() {
        let mut cache = ByteLru::new(10);
        cache.insert("a".into(), 1, 6);
        cache.insert("a".into(), 2, 3);
        assert_eq!(cache.get("a"), Some(&2));
        assert_eq!(cache.used(), 3);
        assert_eq!(cache.len(), 1);
    }
}
