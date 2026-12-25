//! Keep each random stream's position across a save, without changing the generator.
//!
//! A stream is saved as its seed and how many 32-bit and 64-bit values it has produced.
//! Loading starts the stream from the seed and produces that many values again, which
//! lands on the same position whatever order the draws came in.
use super::{CountingRng, RngBundle, SmallRng};
use rand::RngCore;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::rc::Rc;

/// More values than any game draws from one stream. A pasted save claiming more is refused
/// so that loading it cannot hang the page.
const MAX_SAVED_VALUES: u64 = 10_000_000;

#[derive(Serialize, Deserialize)]
struct SavedStream {
    seed: u64,
    draws: u64,
    values_32: u64,
    values_64: u64,
}

impl Serialize for CountingRng<SmallRng> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SavedStream {
            seed: self.seed,
            draws: self.draws,
            values_32: self.values_32,
            values_64: self.values_64,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CountingRng<SmallRng> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let saved = SavedStream::deserialize(deserializer)?;
        if saved.values_32.saturating_add(saved.values_64) > MAX_SAVED_VALUES {
            return Err(serde::de::Error::custom(
                "saved random stream is longer than any game",
            ));
        }
        let mut stream = Self::new(saved.seed);
        for _ in 0..saved.values_32 {
            stream.rng.next_u32();
        }
        for _ in 0..saved.values_64 {
            stream.rng.next_u64();
        }
        stream.draws = saved.draws;
        stream.values_32 = saved.values_32;
        stream.values_64 = saved.values_64;
        Ok(stream)
    }
}

/// Save the game's random streams.
///
/// # Errors
/// Returns an error if the serializer cannot write the streams.
pub fn serialize<S: Serializer>(
    value: &Option<Rc<RngBundle>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    value.as_deref().serialize(serializer)
}

/// Load the game's random streams at the position they were saved at.
///
/// # Errors
/// Refuses a malformed save, or one claiming more draws than any game makes.
pub fn deserialize<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Rc<RngBundle>>, D::Error> {
    Option::<RngBundle>::deserialize(deserializer).map(|value| value.map(Rc::new))
}
