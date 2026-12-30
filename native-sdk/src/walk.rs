//! A biome search in small pieces: square tiles in rings round where it starts, nearest first, a few
//! milliseconds of them a tick, so that it can go very far without the server standing still. The
//! same file is in Nature's Compass and Alice Dolls Restringed.

use std::time::{Duration, Instant};

use mod_api::{BiomeSearch, LevelRef, ServerHost};

/// The farthest it looks, in blocks, and for a biome under the ground, which is many heights' work.
pub const REACH: i32 = 65_536;
const REACH_UNDER: i32 = 16_384;
/// A tile's middle to its side, in blocks: near ones are small, looked at every 32 blocks. After
/// [`NEAR_RINGS`] of those come large ones, every 128, from the large ring that begins inside them.
const TILE: i32 = 256;
const NEAR_RINGS: i32 = 7;
const LARGE: i32 = 1024;
const FIRST_LARGE: i32 = 2;
/// The one height the surface's biomes are looked for at: over the ground, where no cave's is.
const SURFACE: i32 = 192;
/// The caves' biomes are looked for at this height and every 48 blocks up and down from it.
const CAVES: i32 = -8;
/// The longest a tick of it may be, and the shortest; between them it takes what the server has over.
const MOST: Duration = Duration::from_millis(15);
const LEAST: Duration = Duration::from_millis(2);
/// The server's tick, with the search in it, is kept to this, in milliseconds.
const TICK_MS: f64 = 40.0;

pub struct Walk {
    origin: [i32; 3],
    ring: i32,
    tile: usize,
    best: Option<([i32; 3], i64)>,
    /// A biome under the ground.
    under: bool,
}

pub enum Step {
    Going,
    Found([i32; 3]),
    Nothing,
}

fn under_ground(biome: &str) -> bool {
    ["cave", "deep_dark", "grotto", "spider_nest", "underground"].iter().any(|w| biome.contains(w))
}

/// The tiles of ring `k` round the middle one, as steps of a tile across.
fn ring_tiles(k: i32) -> Vec<(i32, i32)> {
    if k == 0 {
        return vec![(0, 0)];
    }
    (-k..=k).flat_map(|i| [(i, -k), (i, k)]).chain((1 - k..k).flat_map(|j| [(-k, j), (k, j)])).collect()
}

/// The `n`th ring searched: which ring of its tiles it is, half a tile, and the steps across and up.
fn ring(n: i32, under: bool) -> (i32, i32, i32, i32) {
    if under {
        (n, TILE, if n < NEAR_RINGS { 64 } else { 128 }, 48)
    } else if n < NEAR_RINGS {
        (n, TILE, 32, 4096)
    } else {
        (n - NEAR_RINGS + FIRST_LARGE, LARGE, 128, 4096)
    }
}

/// What of a tick to spend when the server's take `average` milliseconds.
fn budget(average: f64) -> Duration {
    Duration::from_secs_f64((TICK_MS - average).max(0.0) / 1000.0).clamp(LEAST, MOST)
}

fn average_ms(host: &dyn ServerHost) -> f64 {
    let times: Vec<u64> = host.tick_times().into_iter().filter(|&t| t > 0).collect();
    if times.is_empty() { 0.0 } else { times.iter().sum::<u64>() as f64 / times.len() as f64 / 1.0e6 }
}

fn flat(a: [i32; 3], b: [i32; 3]) -> i64 {
    let (x, z) = (i64::from(a[0]) - i64::from(b[0]), i64::from(a[2]) - i64::from(b[2]));
    x * x + z * z
}

impl Walk {
    pub fn new(biome: &str, origin: [i32; 3]) -> Self {
        Self { origin, ring: 0, tile: 0, best: None, under: under_ground(biome) }
    }

    /// How far it looks, in blocks.
    pub fn reach(&self) -> i32 {
        if self.under { REACH_UNDER } else { REACH }
    }

    /// Whether the height it finds means something.
    pub fn under(&self) -> bool {
        self.under
    }

    /// How far out it has looked, in blocks.
    pub fn looked(&self) -> i32 {
        let (k, half, ..) = ring(self.ring, self.under);
        ((2 * k - 1) * half).max(0)
    }

    /// A tick of it.
    pub fn step(&mut self, host: &dyn ServerHost, level: LevelRef, biome: &str) -> Step {
        let (started, most) = (Instant::now(), budget(average_ms(host)));
        self.go(|| started.elapsed() < most, |search| level.find_closest_biome(host, biome, search).map(|f| f.position))
    }

    /// One tile at least, then on while there is `time`.
    fn go(&mut self, time: impl Fn() -> bool, mut look: impl FnMut(BiomeSearch) -> Option<[i32; 3]>) -> Step {
        let (mut k, mut half, mut across, mut up) = ring(self.ring, self.under);
        let mut tiles = ring_tiles(k);
        loop {
            if let Some(&(i, j)) = tiles.get(self.tile) {
                let y = if self.under { CAVES } else { SURFACE };
                let middle = [
                    self.origin[0].saturating_add(2 * half * i),
                    y,
                    self.origin[2].saturating_add(2 * half * j),
                ];
                if let Some(at) = look(BiomeSearch::new(middle, half, across, up)) {
                    let d = flat(self.origin, at);
                    if self.best.is_none_or(|(_, b)| d < b) {
                        self.best = Some((at, d));
                    }
                }
                self.tile += 1;
            } else {
                // A ring done: the next holds nothing nearer than its inner edge.
                let inner = i64::from((2 * k + 1) * half);
                if let Some((at, d)) = self.best
                    && d <= inner * inner
                {
                    return Step::Found(at);
                }
                self.ring += 1;
                self.tile = 0;
                if self.looked() > self.reach() {
                    return self.best.map_or(Step::Nothing, |(at, _)| Step::Found(at));
                }
                (k, half, across, up) = ring(self.ring, self.under);
                tiles = ring_tiles(k);
                continue;
            }
            if !time() {
                return Step::Going;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rings_cover_each_tile_once() {
        let mut seen = std::collections::HashSet::new();
        for k in 0..4 {
            for t in ring_tiles(k) {
                assert!(seen.insert(t), "{t:?}");
                assert_eq!(t.0.abs().max(t.1.abs()), k);
            }
        }
        assert_eq!(seen.len(), 49);
    }

    #[test]
    fn the_nearest_is_found_a_tile_at_a_time() {
        // One in a far corner of the third ring, a nearer one straight on in the fourth.
        let places = [[1500, 70, 1500], [2000, 70, 0]];
        let mut walk = Walk::new("minecraft:desert", [0, 64, 0]);
        let mut ticks = 0;
        let found = loop {
            ticks += 1;
            let step = walk.go(|| false, |s| {
                places.into_iter().find(|p| (0..3).step_by(2).all(|i| (p[i] - s.origin[i]).abs() <= s.radius))
            });
            match step {
                Step::Going => {}
                Step::Found(at) => break at,
                Step::Nothing => panic!("nothing"),
            }
        };
        assert_eq!(found, places[1]);
        assert_eq!(ticks, 82, "a tile a tick, and the ring's end");
    }

    #[test]
    fn it_ends_at_its_reach_and_every_piece_is_small() {
        for biome in ["minecraft:nowhere", "minecraft:no_cave"] {
            let mut walk = Walk::new(biome, [0, 64, 0]);
            let mut columns = 0;
            let end = walk.go(|| true, |s| {
                let across = 2 * i64::from(s.radius / s.horizontal_step) + 1;
                let up = 383 / i64::from(s.vertical_step) + 1;
                assert!(across * across * up <= 648, "some milliseconds at most");
                columns += across * across;
                None
            });
            assert!(matches!(end, Step::Nothing));
            assert!(walk.looked() > walk.reach());
            assert!(columns < 1_500_000, "{columns}: a minute or two at the most");
        }
    }

    #[test]
    fn the_large_rings_leave_no_gap() {
        let (k, half, ..) = ring(NEAR_RINGS - 1, false);
        let (l, large, ..) = ring(NEAR_RINGS, false);
        assert!((2 * l - 1) * large <= (2 * k + 1) * half);
    }

    #[test]
    fn a_busy_server_is_left_alone() {
        assert_eq!(budget(5.0), MOST);
        assert_eq!(budget(60.0), LEAST);
        assert!(budget(32.0) < MOST && budget(32.0) > LEAST);
        assert!(under_ground("minecraft:lush_caves") && under_ground("minecraft:deep_dark") && !under_ground("minecraft:desert"));
    }
}
