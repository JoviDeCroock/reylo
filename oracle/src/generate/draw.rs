//! The choice stream every generated case is drawn from.
//!
//! A generator never reads randomness directly: it asks a [`Draw`] for bounded whole numbers, and
//! the draw records each answer on its tape. Drawn at random, the answers come from a seed, so a
//! case is reproducible from the seed alone. Replayed, the answers come from a tape, and a tape
//! that runs out answers 0. Shrinking a failure is then a search over tapes: shorter tapes and
//! smaller numbers, each replayed through the same generator, kept while the case still fails.
//! Every generator is written so that 0 is its simplest answer (the first option, a feature left
//! out, the fewest items), so a smaller tape is a simpler case.

/// SplitMix64: a small, fast, well-mixed generator, enough to draw cases from.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// One seed made from several numbers, so that each part of a run draws from a stream of its own.
/// Each number is folded into a state already mixed, so that no two lists of small numbers meet.
pub fn mix(parts: &[u64]) -> u64 {
    parts.iter().fold(0x5EED, |state, &part| Rng::new(state ^ part).next())
}

/// The most choices one case may make, so that a generator that recurses never runs away.
const LIMIT: usize = 50_000;

pub struct Draw {
    /// The answers given, each within its bound: the tape that replays this case.
    used: Vec<u64>,
    /// The tape being replayed, where this draw replays one.
    tape: Vec<u64>,
    rng: Option<Rng>,
}

impl Draw {
    pub fn random(seed: u64) -> Draw {
        Draw { used: Vec::new(), tape: Vec::new(), rng: Some(Rng::new(seed)) }
    }

    pub fn replay(tape: &[u64]) -> Draw {
        Draw { used: Vec::new(), tape: tape.to_vec(), rng: None }
    }

    /// The answers this draw gave, which replay it.
    pub fn tape(&self) -> &[u64] {
        &self.used
    }

    /// A whole number below `n`, or 0 where `n` is 0 or 1. A replayed answer past the bound is the
    /// bound's last value.
    pub fn below(&mut self, n: u64) -> u64 {
        let n = n.max(1);
        let at = self.used.len();
        let raw = if at >= LIMIT {
            0
        } else if at < self.tape.len() {
            self.tape[at]
        } else if let Some(rng) = &mut self.rng {
            rng.next() % n
        } else {
            0
        };
        let value = raw.min(n - 1);
        if at < LIMIT {
            self.used.push(value);
        }
        value
    }

    /// An index into a list of `n` items.
    pub fn index(&mut self, n: usize) -> usize {
        self.below(n as u64) as usize
    }

    /// True with about `percent` in a hundred; false is the simpler answer.
    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) >= 100 - percent.min(100)
    }

    /// One of `items`, the first being the simplest.
    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.index(items.len())]
    }

    /// An index chosen by weight, the first being the simplest.
    pub fn weighted(&mut self, weights: &[u64]) -> usize {
        let total: u64 = weights.iter().sum();
        let mut at = self.below(total.max(1));
        for (i, &w) in weights.iter().enumerate() {
            if at < w {
                return i;
            }
            at -= w;
        }
        0
    }

    /// A count in `lo..=hi`, the low end being the simplest.
    pub fn count(&mut self, lo: usize, hi: usize) -> usize {
        lo + self.index(hi.saturating_sub(lo) + 1)
    }

    /// Whether the draw has run out of room, past which every answer is 0.
    pub fn exhausted(&self) -> bool {
        self.used.len() >= LIMIT
    }
}

/// The tapes a failing tape shrinks to, simplest first: runs of choices removed, then runs zeroed,
/// then each choice made smaller. The caller replays each and keeps the first that still fails.
/// Each is made only when it is asked for, so a long tape costs a copy per candidate tried rather
/// than one per candidate there is; a candidate made before is skipped, by its hash.
pub fn candidates(tape: &[u64]) -> impl Iterator<Item = Vec<u64>> + '_ {
    let n = tape.len();
    // The tail cut off, by halves: a generator reads a tape left to right, so its end is the
    // last things drawn.
    let halves = std::iter::successors(Some(n / 2), |k| Some(k / 2)).take_while(|&k| k > 0).map(move |keep| tape[..keep].to_vec());
    let removed = [8usize, 4, 2, 1].into_iter().filter(move |&size| size <= n).flat_map(move |size| {
        (0..=n - size).rev().map(move |at| {
            let mut t = tape.to_vec();
            t.drain(at..at + size);
            t
        })
    });
    let zeroed = [8usize, 4, 2].into_iter().filter(move |&size| size <= n).flat_map(move |size| {
        (0..=n - size).filter(move |&at| tape[at..at + size].iter().any(|&v| v != 0)).map(move |at| {
            let mut t = tape.to_vec();
            t[at..at + size].iter_mut().for_each(|v| *v = 0);
            t
        })
    });
    let smaller = (0..n).flat_map(move |at| {
        let v = tape[at];
        [0, v / 2, v.saturating_sub(1)].into_iter().filter(move |&s| s < v).map(move |s| {
            let mut t = tape.to_vec();
            t[at] = s;
            t
        })
    });
    let mut seen = std::collections::HashSet::new();
    halves.chain(removed).chain(zeroed).chain(smaller).filter(move |t| {
        use std::hash::{BuildHasher, BuildHasherDefault};
        t.as_slice() != tape && seen.insert(BuildHasherDefault::<std::collections::hash_map::DefaultHasher>::default().hash_one(t))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tape_replays_what_it_drew() {
        let mut d = Draw::random(7);
        let drawn: Vec<u64> = (0..20).map(|i| d.below(i + 2)).collect();
        let mut again = Draw::replay(d.tape());
        let replayed: Vec<u64> = (0..20).map(|i| again.below(i + 2)).collect();
        assert_eq!(drawn, replayed);
        // A tape that runs out answers 0, and an answer past its bound is the bound's last value.
        let mut short = Draw::replay(&[9]);
        assert_eq!(short.below(3), 2);
        assert_eq!(short.below(3), 0);
        assert!(!Draw::replay(&[]).chance(99));
    }

    #[test]
    fn mixed_seeds_differ() {
        let mut seen = std::collections::HashSet::new();
        for seed in 0..64 {
            for case in 0..64 {
                assert!(seen.insert(mix(&[seed, case, 1])), "seed {seed}, case {case}");
            }
        }
    }

    #[test]
    fn candidates_are_simpler() {
        let tape = vec![3, 0, 5, 1];
        let all: Vec<Vec<u64>> = candidates(&tape).collect();
        assert!(all.iter().all(|t| t.len() < tape.len() || t.iter().sum::<u64>() < tape.iter().sum::<u64>()));
        assert!(all.contains(&vec![3, 0, 5]) && all.contains(&vec![0, 0, 5, 1]));
    }
}
