//! Keep finished frames through their last use in holds and reverse passes.
use std::collections::{HashMap, hash_map::Entry};

// A placed back-and-forth path has at most 61 distinct geometries. Longer energy
// profiles can have thousands; cap their retained pixel buffers at about 107 MiB
// for 1080 px NV12 (or 71 MiB for indexed GIF).
const CAPACITY: usize = 64;

pub(crate) struct FrameCache<T> {
    last_use: HashMap<usize, usize>,
    frames: HashMap<usize, T>,
    release: Option<usize>,
    per_frame: bool,
}

impl<T> FrameCache<T> {
    pub(crate) fn new(sequence: &[usize], per_frame: bool) -> Self {
        let last_use = if per_frame {
            HashMap::new()
        } else {
            sequence
                .iter()
                .enumerate()
                .map(|(i, &key)| (key, i))
                .collect()
        };
        Self {
            last_use,
            frames: HashMap::new(),
            release: None,
            per_frame,
        }
    }

    pub(crate) fn frame<E>(
        &mut self,
        i: usize,
        key: usize,
        paint: impl FnOnce() -> Result<T, E>,
    ) -> Result<&T, E> {
        if let Some(key) = self.release.take() {
            self.frames.remove(&key);
        }
        if self.frames.len() == CAPACITY
            && !self.frames.contains_key(&key)
            && let Some(farthest) = self
                .frames
                .keys()
                .copied()
                .max_by_key(|k| self.last_use.get(k).copied())
        {
            self.frames.remove(&farthest);
        }
        if self.per_frame || self.last_use.get(&key) == Some(&i) {
            self.release = Some(key);
        }
        Ok(match self.frames.entry(key) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(paint()?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_profile_returns_the_right_frames_with_bounded_memory() {
        let forward = 0..(CAPACITY + 12);
        let keys: Vec<_> = forward.clone().chain(forward.rev()).collect();
        let mut cache = FrameCache::new(&keys, false);
        for (i, &key) in keys.iter().enumerate() {
            let frame = cache.frame(i, key, || Ok::<_, ()>(key)).unwrap();
            assert_eq!(*frame, key);
            assert!(cache.frames.len() <= CAPACITY);
        }
    }
}
