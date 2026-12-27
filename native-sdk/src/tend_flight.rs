
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

pub(crate) const KICK: f32 = 2.0;
pub(crate) const LANCE_KICK: f32 = 2.5;
pub(crate) const KICK_THROW: f64 = 2.0;

pub(crate) static ASSAULTING: LazyLock<Mutex<HashMap<u128, u64>>> = LazyLock::new(Default::default);
pub(crate) static KICKS: LazyLock<Mutex<Vec<(u32, u128)>>> = LazyLock::new(Default::default);
pub(crate) static ENDED: LazyLock<Mutex<HashSet<u128>>> = LazyLock::new(Default::default);
