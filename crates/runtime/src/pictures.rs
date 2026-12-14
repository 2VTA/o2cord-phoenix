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
      atomic::{
         AtomicBool,
         AtomicU32,
         AtomicU64,
         Ordering,
      },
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

/// The least a nameplate is opaque, as an `f32`'s bits. 0 leaves it to Discord.
static NAMEPLATE_OPACITY: AtomicU32 = AtomicU32::new(0);

pub fn set_nameplate_opacity(opacity: f32) {
   NAMEPLATE_OPACITY.store(opacity.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
}

#[must_use]
pub fn nameplate_opacity() -> f32 {
   f32::from_bits(NAMEPLATE_OPACITY.load(Ordering::Relaxed))
}

/// A profile's picture, and how it sits: the zoom, then the point of it kept in
/// sight, in percent.
#[derive(Clone, Debug, PartialEq)]
pub struct Background {
   pub url:  String,
   pub zoom: f32,
   pub at:   [f32; 2],
}

/// By a profile's two colors and the server it is for, 0 for everywhere.
static BACKGROUNDS: LazyLock<RwLock<HashMap<([u32; 2], u64), Background>>> =
   LazyLock::new(RwLock::default);

/// The server that is open, 0 in direct messages and before one is known.
static SERVER: AtomicU64 = AtomicU64::new(0);

/// Says which server is open, and returns the one before.
pub fn set_server(server: u64) -> u64 {
   SERVER.swap(server, Ordering::Relaxed)
}

#[must_use]
pub fn server() -> u64 {
   SERVER.load(Ordering::Relaxed)
}

/// Whether the friends are shown, and no channel.
static FRIENDS: AtomicBool = AtomicBool::new(false);

static CHANNEL: AtomicU64 = AtomicU64::new(0);

/// The channel that is open, 0 for none.
pub fn channel() -> u64 {
   CHANNEL.load(Ordering::Relaxed)
}

pub fn set_channel(channel: u64) {
   CHANNEL.store(channel, Ordering::Relaxed);
}

pub fn set_friends(shown: bool) {
   FRIENDS.store(shown, Ordering::Relaxed);
}

#[must_use]
pub fn friends() -> bool {
   FRIENDS.load(Ordering::Relaxed)
}

/// Pictures behind somebody's tile in a call, by who and the server it is for,
/// 0 for everywhere.
static TILES: LazyLock<RwLock<HashMap<(u64, u64), String>>> = LazyLock::new(RwLock::default);

/// Gives `user`'s call tile the picture at `url` in `server`, or takes it away
/// with an empty one.
pub fn set_tile(user: u64, server: u64, url: String) {
   if let Ok(mut tiles) = TILES.write() {
      if url.is_empty() {
         tiles.remove(&(user, server));
      } else {
         tiles.insert((user, server), url);
      }
   }
}

/// The picture behind `user`'s call tile while the open server is shown.
#[must_use]
pub fn tile(user: u64) -> Option<String> {
   let tiles = TILES.read().ok()?;
   tiles
      .get(&(user, server()))
      .or_else(|| tiles.get(&(user, 0)))
      .cloned()
}

/// Gives the profile drawn in exactly these two colors a picture: while
/// `server` is open, or everywhere else with 0.
pub fn set_background(colors: [u32; 2], server: u64, background: Background) {
   if let Ok(mut backgrounds) = BACKGROUNDS.write() {
      backgrounds.insert((colors.map(|color| color & 0xFF_FFFF), server), background);
   }
}

/// Width over height of the pictures read so far, 0 while one is being read.
static SHAPES: LazyLock<RwLock<HashMap<String, f32>>> = LazyLock::new(RwLock::default);

/// Enough of a file to hold its size, also after a JPEG's own preview.
const HEAD: usize = 64 * 1024;

/// Width over height of the picture at `url`, once known. The first call reads
/// the start of the file in the background.
#[must_use]
pub fn shape(url: &str) -> Option<f32> {
   if let Some(&shape) = SHAPES.read().ok()?.get(url) {
      return (shape > 0.0).then_some(shape);
   }
   SHAPES.write().ok()?.insert(url.to_owned(), 0.0);
   let url = url.to_owned();
   std::thread::spawn(move || {
      let answer = crate::fetch::send(&crate::fetch::Request {
         url: url.clone(),
         method: "GET".to_owned(),
         headers: vec![("Range".to_owned(), format!("bytes=0-{}", HEAD - 1))],
         body: None,
         follow_redirects: true,
      });
      let size = answer.ok().and_then(|answer| size_in(&answer.body));
      let Ok(mut shapes) = SHAPES.write() else {
         return;
      };
      match size {
         #[expect(clippy::cast_precision_loss, reason = "sizes of pictures are small")]
         Some([width, height]) => shapes.insert(url, width as f32 / height as f32),
         // Asked again the next time its profile is drawn anew.
         None => shapes.remove(&url),
      };
   });
   None
}

/// Width over height of the picture in `file`.
#[must_use]
#[expect(clippy::cast_precision_loss, reason = "sizes of pictures are small")]
pub fn shape_in(file: &[u8]) -> Option<f32> {
   size_in(file).map(|[width, height]| width as f32 / height as f32)
}

/// The width and height a PNG, GIF, WebP or JPEG file starts with.
fn size_in(file: &[u8]) -> Option<[u32; 2]> {
   let big = |at: usize| Some(u32::from(u16::from_be_bytes(file.get(at..at + 2)?.try_into().ok()?)));
   let little = |at: usize| Some(u32::from(u16::from_le_bytes(file.get(at..at + 2)?.try_into().ok()?)));
   let size = if file.starts_with(b"\x89PNG") {
      let word = |at: usize| Some(u32::from_be_bytes(file.get(at..at + 4)?.try_into().ok()?));
      [word(16)?, word(20)?]
   } else if file.starts_with(b"GIF8") {
      [little(6)?, little(8)?]
   } else if file.starts_with(b"RIFF") && file.get(8..12)? == b"WEBP" {
      match file.get(12..16)? {
         b"VP8 " => [little(26)? & 0x3FFF, little(28)? & 0x3FFF],
         b"VP8L" => {
            let bits = u32::from_le_bytes(file.get(21..25)?.try_into().ok()?);
            [(bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1]
         },
         b"VP8X" => {
            let three = |at: usize| {
               Some(little(at)? + (u32::from(*file.get(at + 2)?) << 16) + 1)
            };
            [three(24)?, three(27)?]
         },
         _ => return None,
      }
   } else if file.starts_with(&[0xFF, 0xD8]) {
      let mut at = 2;
      loop {
         let &[0xFF, kind] = file.get(at..at + 2)? else {
            return None;
         };
         // A start of frame: every 0xC0 block but the Huffman, arithmetic and
         // extension ones.
         if matches!(kind, 0xC0..=0xCF) && !matches!(kind, 0xC4 | 0xC8 | 0xCC) {
            break [big(at + 7)?, big(at + 5)?];
         }
         at += 2 + usize::try_from(big(at + 2)?).ok()?;
      }
   } else {
      return None;
   };
   size.iter().all(|&side| side > 0).then_some(size)
}

#[must_use]
pub fn background(primary: u32, secondary: u32) -> Option<Background> {
   let colors = [primary, secondary].map(|color| color & 0xFF_FFFF);
   let backgrounds = BACKGROUNDS.read().ok()?;
   backgrounds
      .get(&(colors, server()))
      .or_else(|| backgrounds.get(&(colors, 0)))
      .cloned()
}

/// What plays while a profile is open: where the file is, where in it to start
/// and for how long, both in seconds, and how loud, up to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Song {
   pub url:    String,
   pub start:  f64,
   pub length: f64,
   pub volume: f64,
}

static SONGS: LazyLock<RwLock<HashMap<[u32; 2], Song>>> = LazyLock::new(RwLock::default);

/// Gives the profile drawn in exactly these two colors a song, or takes it.
pub fn set_song(colors: [u32; 2], song: Option<Song>) {
   if let Ok(mut songs) = SONGS.write() {
      let colors = colors.map(|color| color & 0xFF_FFFF);
      match song {
         Some(song) => songs.insert(colors, song),
         None => songs.remove(&colors),
      };
   }
}

#[must_use]
pub fn song(primary: u32, secondary: u32) -> Option<Song> {
   let colors = [primary, secondary].map(|color| color & 0xFF_FFFF);
   SONGS.read().ok()?.get(&colors).cloned()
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

   #[test]
   fn a_profile_is_known_by_its_two_colors() {
      let picture = Background {
         url:  "https://example.com/a.png".to_owned(),
         zoom: 1.0,
         at:   [50.0, 50.0],
      };
      set_background([0x10_2030, 0x40_5060], 0, picture.clone());
      // Phoenix keeps an opaque alpha with them.
      assert_eq!(background(0xFF10_2030, 0xFF40_5060), Some(picture.clone()));
      assert_eq!(background(0x40_5060, 0x10_2030), None);
      // A server's own picture, only while that server is open.
      let here = Background { zoom: 2.0, ..picture.clone() };
      set_background([0x10_2030, 0x40_5060], 7, here.clone());
      assert_eq!(background(0x10_2030, 0x40_5060), Some(picture.clone()));
      set_server(7);
      assert_eq!(background(0x10_2030, 0x40_5060), Some(here));
      set_server(8);
      assert_eq!(background(0x10_2030, 0x40_5060), Some(picture));
      set_server(0);
   }

   #[test]
   fn sizes_of_every_kind_of_picture() {
      let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
      png.extend([0, 0, 4, 148, 0, 0, 3, 9]);
      assert_eq!(size_in(&png), Some([1172, 777]));
      assert_eq!(size_in(b"GIF89a\x20\x03\xc2\x01"), Some([800, 450]));
      // An `APP0` block, a Huffman table, then the frame.
      let jpeg = [
         0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 1, 2, 0xFF, 0xC4, 0, 3, 9, 0xFF, 0xC2, 0, 17, 8, 2, 40, 2,
         224, 3,
      ];
      assert_eq!(size_in(&jpeg), Some([736, 552]));
      let mut webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0".to_vec();
      webp.extend([0xA6, 2, 0, 0xC3, 1, 0]);
      assert_eq!(size_in(&webp), Some([679, 452]));
      assert_eq!(size_in(b"<html>"), None);
      assert_eq!(size_in(&jpeg[..12]), None);
   }
}
