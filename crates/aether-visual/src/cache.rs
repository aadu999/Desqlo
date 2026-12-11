//! Bounded, deterministic LRU cache of content-addressed visual tiles.
//!
//! The same structure is used on both ends of the link: the host keeps a *mirror*
//! (`VisualTileCache<()>`) that predicts the viewer's cache, and the viewer keeps the
//! decoded pixels (`VisualTileCache<Vec<u8>>`). Both evict in strict least-recently-used
//! order driven only by the sequence of `insert`/`touch` calls, so identical op streams
//! keep them in lockstep. Only ordered maps are used, so behaviour never depends on hash
//! iteration order.

use std::collections::BTreeMap;
use std::fmt;

use sha2::{Digest, Sha256};

/// 256-bit SHA-256 content identifier of a tile (`width`, `height` and RGBA pixels).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentId(pub [u8; 32]);

impl ContentId {
    /// Hashes a tile's geometry and tightly packed RGBA pixels.
    pub fn of_tile(width: u32, height: u32, rgba: &[u8]) -> Self {
        let mut h = Sha256::new();
        h.update(b"aether.tile.v1");
        h.update(width.to_le_bytes());
        h.update(height.to_le_bytes());
        h.update(rgba);
        let digest = h.finalize();
        let mut out = [0u8; 32];
        out.copy_from_slice(&digest);
        Self(out)
    }
}

impl fmt::Debug for ContentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ContentId(")?;
        for b in &self.0[..6] {
            write!(f, "{b:02x}")?;
        }
        write!(f, "…)")
    }
}

/// Capacity limits of a visual cache (advertised by the viewer in `CACHE_CAPS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheLimits {
    pub max_entries: usize,
    /// Budget for decoded pixel bytes (`w * h * 4` per entry).
    pub max_bytes: usize,
}

impl Default for CacheLimits {
    fn default() -> Self {
        // 2048 full 64x64 tiles = 32 MiB of decoded RGBA.
        Self {
            max_entries: 2048,
            max_bytes: 2048 * 64 * 64 * 4,
        }
    }
}

/// Result of inserting into the cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InsertOutcome {
    /// Stored; the listed entries were evicted (oldest first) to make room.
    Stored { evicted: Vec<ContentId> },
    /// The entry alone exceeds the byte budget (or the cache has zero capacity).
    TooLarge,
}

#[derive(Debug, Clone)]
struct Entry<V> {
    value: V,
    bytes: usize,
    tick: u64,
}

/// Deterministic LRU cache bounded by entry count and byte size.
#[derive(Debug, Clone)]
pub struct VisualTileCache<V> {
    limits: CacheLimits,
    entries: BTreeMap<ContentId, Entry<V>>,
    /// Recency order: tick -> id. Smallest tick is least recently used.
    order: BTreeMap<u64, ContentId>,
    bytes: usize,
    tick: u64,
}

impl<V> VisualTileCache<V> {
    pub fn new(limits: CacheLimits) -> Self {
        Self {
            limits,
            entries: BTreeMap::new(),
            order: BTreeMap::new(),
            bytes: 0,
            tick: 0,
        }
    }

    pub fn limits(&self) -> CacheLimits {
        self.limits
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn contains(&self, id: &ContentId) -> bool {
        self.entries.contains_key(id)
    }

    /// Looks up an entry without changing recency.
    pub fn peek(&self, id: &ContentId) -> Option<&V> {
        self.entries.get(id).map(|e| &e.value)
    }

    /// Looks up an entry and marks it most recently used.
    pub fn touch(&mut self, id: &ContentId) -> Option<&V> {
        self.tick += 1;
        let tick = self.tick;
        let e = self.entries.get_mut(id)?;
        self.order.remove(&e.tick);
        e.tick = tick;
        self.order.insert(tick, *id);
        Some(&e.value)
    }

    /// Inserts (or refreshes) an entry, evicting least recently used entries until both
    /// limits hold.
    pub fn insert(&mut self, id: ContentId, value: V, bytes: usize) -> InsertOutcome {
        if self.limits.max_entries == 0 || bytes > self.limits.max_bytes {
            self.remove(&id);
            return InsertOutcome::TooLarge;
        }
        self.remove(&id);
        let mut evicted = Vec::new();
        while self.entries.len() + 1 > self.limits.max_entries
            || self.bytes + bytes > self.limits.max_bytes
        {
            match self.pop_lru() {
                Some(old) => evicted.push(old),
                None => break,
            }
        }
        self.tick += 1;
        self.order.insert(self.tick, id);
        self.entries.insert(
            id,
            Entry {
                value,
                bytes,
                tick: self.tick,
            },
        );
        self.bytes += bytes;
        InsertOutcome::Stored { evicted }
    }

    /// Removes an entry; returns `true` if it was present.
    pub fn remove(&mut self, id: &ContentId) -> bool {
        match self.entries.remove(id) {
            Some(e) => {
                self.order.remove(&e.tick);
                self.bytes -= e.bytes;
                true
            }
            None => false,
        }
    }

    /// The id that would be evicted next.
    pub fn lru(&self) -> Option<ContentId> {
        self.order.values().next().copied()
    }

    fn pop_lru(&mut self) -> Option<ContentId> {
        let (_, id) = self.order.pop_first()?;
        if let Some(e) = self.entries.remove(&id) {
            self.bytes -= e.bytes;
        }
        Some(id)
    }

    /// Ids in eviction order (least recently used first).
    pub fn ids_by_recency(&self) -> Vec<ContentId> {
        self.order.values().copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u32) -> ContentId {
        ContentId::of_tile(1, 1, &n.to_le_bytes())
    }

    #[test]
    fn content_id_depends_on_geometry_and_pixels() {
        let px = [7u8; 16];
        assert_eq!(ContentId::of_tile(2, 2, &px), ContentId::of_tile(2, 2, &px));
        assert_ne!(ContentId::of_tile(2, 2, &px), ContentId::of_tile(4, 1, &px));
        assert_ne!(
            ContentId::of_tile(2, 2, &px),
            ContentId::of_tile(2, 2, &[8u8; 16])
        );
    }

    #[test]
    fn evicts_least_recently_used_by_entry_count() {
        let mut c = VisualTileCache::new(CacheLimits {
            max_entries: 3,
            max_bytes: 1000,
        });
        for n in 0..3 {
            assert_eq!(
                c.insert(id(n), n, 10),
                InsertOutcome::Stored { evicted: vec![] }
            );
        }
        assert!(c.touch(&id(0)).is_some());
        assert_eq!(
            c.insert(id(3), 3, 10),
            InsertOutcome::Stored {
                evicted: vec![id(1)]
            }
        );
        assert_eq!(c.ids_by_recency(), vec![id(2), id(0), id(3)]);
    }

    #[test]
    fn evicts_by_byte_budget_and_rejects_oversized() {
        let mut c = VisualTileCache::new(CacheLimits {
            max_entries: 100,
            max_bytes: 100,
        });
        c.insert(id(0), (), 40);
        c.insert(id(1), (), 40);
        assert_eq!(
            c.insert(id(2), (), 50),
            InsertOutcome::Stored {
                evicted: vec![id(0)]
            }
        );
        assert_eq!(c.bytes(), 90);
        assert_eq!(c.insert(id(3), (), 101), InsertOutcome::TooLarge);
        assert_eq!(c.bytes(), 90);
    }

    #[test]
    fn reinsert_refreshes_without_double_counting() {
        let mut c = VisualTileCache::new(CacheLimits {
            max_entries: 2,
            max_bytes: 100,
        });
        c.insert(id(0), (), 30);
        c.insert(id(0), (), 30);
        assert_eq!(c.len(), 1);
        assert_eq!(c.bytes(), 30);
    }

    /// Adversarial churn: the cache never exceeds either bound and stays internally
    /// consistent.
    #[test]
    fn bounds_hold_under_random_churn() {
        let limits = CacheLimits {
            max_entries: 37,
            max_bytes: 5000,
        };
        let mut c = VisualTileCache::new(limits);
        let mut s = 0x9E37_79B9_7F4A_7C15u64;
        for _ in 0..20_000 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let key = id((s % 211) as u32);
            match s % 5 {
                0 => {
                    c.remove(&key);
                }
                1 | 2 => {
                    c.touch(&key);
                }
                _ => {
                    let bytes = ((s >> 20) % 700) as usize;
                    c.insert(key, (), bytes);
                }
            }
            assert!(c.len() <= limits.max_entries);
            assert!(c.bytes() <= limits.max_bytes);
            assert_eq!(c.order.len(), c.entries.len());
            assert_eq!(c.bytes, c.entries.values().map(|e| e.bytes).sum::<usize>());
        }
    }
}
