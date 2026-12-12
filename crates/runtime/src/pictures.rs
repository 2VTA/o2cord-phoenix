//! o2cord: pictures Phoenix asks for by product number.
//!
//! Phoenix draws a nameplate from its product number alone
//! (`cdn.discordapp.com/media/v1/collectibles-shop/<number>/static`). A plugin
//! gets a number for a picture of its own here, and the platform's picture
//! hook turns an address with that number back into the picture's.

use std::{
   collections::HashMap,
   sync::{
      LazyLock,
      RwLock,
   },
};

/// Far below any number Discord gives a product, whose first bits are a date.
const NUMBERS: u64 = 1 << 50;

static PICTURES: LazyLock<RwLock<HashMap<u64, String>>> = LazyLock::new(RwLock::default);

/// The number `url` goes by, the same on every start so Phoenix's own picture
/// cache keeps working.
#[must_use]
pub fn number(url: &str) -> u64 {
   let hash = url.bytes().fold(0xCBF2_9CE4_8422_2325_u64, |hash, byte| {
      (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
   });
   let number = (hash ^ (hash >> 50)) % (NUMBERS - 1) + 1;
   if let Ok(mut pictures) = PICTURES.write() {
      pictures.entry(number).or_insert_with(|| url.to_owned());
   }
   number
}

/// The picture behind a number from [`number`].
#[must_use]
pub fn of(number: u64) -> Option<String> {
   (number < NUMBERS)
      .then(|| PICTURES.read().ok()?.get(&number).cloned())
      .flatten()
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_number_leads_back_to_its_picture() {
      let url = "https://example.com/plate.png";
      let first = number(url);
      assert_eq!(first, number(url));
      assert_ne!(first, number("https://example.com/plate.png?v=2"));
      assert_eq!(of(first).as_deref(), Some(url));
      assert_eq!(of(first + 1), None);
      assert_eq!(of(1_200_000_000_000_000_000), None);
   }
}
