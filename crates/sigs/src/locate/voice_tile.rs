//! o2cord: the background of somebody's tile in a call, to put a picture on it.
//!
//! `voice/tile_color.rs` picks the colour from whose it is. A tile is then
//! painted by one of two copies of one helper (they differ in the kind of box),
//! each called by two small functions that are handed the colour.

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
   /// `paint(out, &color, div, &corners) -> out`, both boxes `Div`s.
   pub paint: usize,
   /// The same for the other kind of box, which the call view's tiles are.
   /// None where one painting serves both, as far as 2.0.101652 shows.
   pub paint_other: Option<usize>,
}

pub fn voice_tile(ix: &Index<'_>) -> Found<VoiceTile> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   // 2.0.101652 moved the file into its own crate and put the picking behind a
   // function that reads a global from the app first. That one keeps the old
   // arguments, and is what everything else calls.
   let color = match ix.source("voice/tile_color.rs").one("tile colour") {
      Ok(color) => color,
      Err(_) => {
         let inner = ix.source("voice-view/src/tile_color.rs").one("tile colour")?;
         let callers = inner.callers();
         let outer = callers.iter().collect::<Vec<_>>();
         let [outer] = outer[..] else {
            return Err(format!("the tile colour has {} wrappers", outer.len()));
         };
         ix.function(outer.start)
            .ok_or_else(|| "the tile colour's wrapper has no start".to_owned())?
      },
   };
   // Whether two small functions, `wrapper` one of them, are all that call it.
   let painting = |callee: usize, wrapper: usize| {
      let helper = ix.function(callee)?;
      let users = helper.callers();
      let users = users.iter().collect::<Vec<_>>();
      (users.len() == 2
         && users.iter().all(|user| user.size() <= SMALL)
         && users.iter().any(|user| user.start == wrapper))
      .then_some(helper)
   };
   let callers = color.callers();
   let mut paints = Vec::new();
   for wrapper in callers.iter().filter(|func| func.size() <= SMALL) {
      for callee in wrapper.calls() {
         if painting(callee, wrapper.start).is_some() {
            paints.push(callee);
         }
      }
   }
   paints.sort_unstable();
   paints.dedup();
   let paint = crate::only(paints, "tile painting")?;
   let size = ix.function(paint).map(|helper| helper.size());
   // The other copy is as long, and reached from the big views through one of
   // its own two small functions.
   let mut others = Vec::new();
   for view in callers.iter().filter(|func| func.size() > SMALL) {
      for wrapper in view.calls() {
         let Some(wrapper) = ix.function(wrapper) else {
            continue;
         };
         if wrapper.size() > SMALL {
            continue;
         }
         for callee in wrapper.calls() {
            if callee != paint
               && painting(callee, wrapper.start).map(|helper| helper.size()) == size
            {
               others.push(callee);
            }
         }
      }
   }
   // 2.0.101652 has the big views call it themselves, and it is a few bytes
   // longer than the first: the same first step, one view and one small function.
   if others.is_empty()
      && let Some(first) = ix.function(paint).and_then(|helper| helper.calls().first().copied())
   {
      let near = size.map_or(0, |size| size);
      for view in callers.iter().filter(|func| func.size() > SMALL) {
         for callee in view.calls() {
            let Some(helper) = ix.function(callee) else {
               continue;
            };
            let users = helper.callers();
            let users = users.iter().collect::<Vec<_>>();
            if callee != paint
               && helper.size().abs_diff(near) <= 0x20
               && helper.calls().contains(&first)
               && users.len() == 2
               && users.iter().any(|user| user.size() <= SMALL)
            {
               others.push(callee);
            }
         }
      }
   }
   others.sort_unstable();
   others.dedup();
   Ok(VoiceTile {
      color: color.start,
      paint,
      paint_other: match others[..] {
         [] => None,
         _ => Some(crate::only(others, "other tile painting")?),
      },
   })
}
