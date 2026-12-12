//! o2cord: the background of somebody's tile in a call, to put a picture on it.
//!
//! `voice/tile_color.rs` picks the colour from whose tile it is. Two small
//! functions paint such a colour on a box, both through one helper: the one
//! that also picks the colour itself, and the one the call view hands a colour
//! to, which is the one wanted.

use crate::{
   Found,
   index::{
      Index,
      Isa,
   },
};

/// The wrappers around the painting are about 210 bytes on Windows x86-64.
const SMALL: usize = 0x180;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct VoiceTile {
   /// `tile_color(out, user, _, _, _, app) -> out`.
   pub color: usize,
   /// `paint(out, div, &(radius, color)) -> out`, both boxes `Div`s.
   pub paint: usize,
}

pub fn voice_tile(ix: &Index<'_>) -> Found<VoiceTile> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let color = ix.source("voice/tile_color.rs").one("tile colour")?;
   let mut paints = Vec::new();
   let callers = color.callers();
   for wrapper in callers.iter().filter(|func| func.size() <= SMALL) {
      for callee in wrapper.calls() {
         let Some(helper) = ix.function(callee) else {
            continue;
         };
         let helpers = helper.callers();
         let users = helpers.iter().collect::<Vec<_>>();
         if users.len() != 2 || !users.iter().any(|user| user.start == wrapper.start) {
            continue;
         }
         paints.extend(
            users
               .iter()
               .filter(|user| user.start != wrapper.start && user.size() <= SMALL)
               .map(|user| user.start),
         );
      }
   }
   paints.sort_unstable();
   paints.dedup();
   Ok(VoiceTile {
      color: color.start,
      paint: crate::only(paints, "tile painting")?,
   })
}
