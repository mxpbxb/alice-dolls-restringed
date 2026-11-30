//! The game-independent half of keksi2k's Horizonmatica 0.4.0 (MIT): its schematic loading and
//! placement transforms, which Nitori reads her owner's placements with. Copied unchanged but
//! for its paths; Horizonmatica's other parts (materials, printer, verifier) are left out.
//!
//! MIT License, Copyright (c) 2026 keksi2k. Permission is hereby granted, free of charge, to any
//! person obtaining a copy of this software and associated documentation files (the "Software"),
//! to deal in the Software without restriction, including without limitation the rights to use,
//! copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and
//! to permit persons to whom the Software is furnished to do so, subject to the following
//! conditions: the above copyright notice and this permission notice shall be included in all
//! copies or substantial portions of the Software. THE SOFTWARE IS PROVIDED "AS IS", WITHOUT
//! WARRANTY OF ANY KIND, EXPRESS OR IMPLIED.
#![allow(dead_code, clippy::all)]

pub mod area;
pub mod bitarray;
pub mod formats;
pub mod nbt;
pub mod placement;
pub mod schematic;
pub mod transform;

pub use placement::Placement;
pub use transform::{Mirror, Rotation};
