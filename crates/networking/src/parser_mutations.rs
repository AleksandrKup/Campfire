//! Bounded, reproducible mutation campaigns. No devices, network or real data.
use rand::{Rng, SeedableRng, rngs::StdRng};

pub const MAX_CASE_BYTES: usize = 32 * 1024;

pub struct MutationCorpus {
    random: StdRng,
    seeds: Vec<Vec<u8>>,
    remaining: usize,
}

impl MutationCorpus {
    pub fn new(seed: u64, seeds: Vec<Vec<u8>>, cases: usize) -> Self {
        assert!(!seeds.is_empty());
        assert!(seeds.iter().all(|input| input.len() <= MAX_CASE_BYTES));
        Self {
            random: StdRng::seed_from_u64(seed),
            seeds,
            remaining: cases,
        }
    }
}

impl Iterator for MutationCorpus {
    type Item = Vec<u8>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        let mut input = self.seeds[self.random.random_range(0..self.seeds.len())].clone();
        for _ in 0..self.random.random_range(1..=8) {
            match self.random.random_range(0..5) {
                0 if !input.is_empty() => {
                    let index = self.random.random_range(0..input.len());
                    input[index] ^= self.random.random::<u8>();
                }
                1 if !input.is_empty() => {
                    input.truncate(self.random.random_range(0..=input.len()));
                }
                2 if input.len() < MAX_CASE_BYTES => {
                    input.insert(
                        self.random.random_range(0..=input.len()),
                        self.random.random(),
                    );
                }
                3 if !input.is_empty() => {
                    input.remove(self.random.random_range(0..input.len()));
                }
                _ => {
                    let length = self
                        .random
                        .random_range(0..=64)
                        .min(MAX_CASE_BYTES - input.len());
                    input.extend((0..length).map(|_| self.random.random::<u8>()));
                }
            }
        }
        Some(input)
    }
}
