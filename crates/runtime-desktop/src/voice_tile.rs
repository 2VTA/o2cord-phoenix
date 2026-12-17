//! o2cord: a picture behind somebody's tile in a call.
//!
//! Discord picks a tile's colour from whose it is, then one of two functions
//! paints that colour on the tile's box before anything is put in it. The colour of
//! somebody with a picture is marked with the smallest change of its alpha,
//! which nothing can see, and where a marked colour is painted the picture goes
//! into the box after it ([`phoenix_runtime::pictures::tile`]).

use std::{
   cell::Cell,
   ffi::c_void,
   panic::{
      self,
      AssertUnwindSafe,
   },
   ptr,
   sync::{
      OnceLock,
      PoisonError,
      RwLock,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::voice_tile;

use crate::gpui::{
   self,
   RawDiv,
};

/// `tile_color(out, user, _, _, _, app) -> out`.
type ColorFn = unsafe extern "C" fn(*mut u8, u64, usize, usize, usize, usize) -> *mut u8;
/// `paint(out, &color, div, &corners) -> out`.
type PaintFn =
   unsafe extern "C" fn(*mut RawDiv, *const u8, *mut RawDiv, *const f32) -> *mut RawDiv;

/// In the colour: its kind, then up to two colours as `[h, s, l, a]`. This is
/// the first one's alpha.
const ALPHA: usize = 4 + 12;
/// More people with a picture than this stay as Discord paints them.
const MOST: usize = 4096;
/// A tile's corners when the painting is told none.
const RADIUS: f32 = 8.0;

static COLOR: OnceLock<ColorFn> = OnceLock::new();
static PAINT: [OnceLock<PaintFn>; 2] = [OnceLock::new(), OnceLock::new()];
/// Who has been marked, the mark being the place in this list.
static MARKED: RwLock<Vec<u64>> = RwLock::new(Vec::new());

thread_local! {
   /// The `App` of the render the last colour was picked in.
   static APP: Cell<usize> = const { Cell::new(0) };
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let hooked = crate::located::get("voice_tile::voice_tile", || voice_tile::voice_tile(ix))
      .and_then(|found| {
         // SAFETY: the two functions the locator found, whose arguments the
         // detours forward unchanged.
         for (slot, at, detour) in [
            (&PAINT[0], Some(found.paint), painted::<0> as *const () as usize),
            (&PAINT[1], found.paint_other, painted::<1> as *const () as usize),
         ] {
            let Some(at) = at else { continue };
            // SAFETY: as above.
            let paint = unsafe { image.hook_entry(at, detour) }.map_err(|err| err.to_string())?;
            // SAFETY: the trampoline keeps the signature.
            let _ = slot.set(unsafe { std::mem::transmute::<usize, PaintFn>(paint) });
         }
         // SAFETY: as above.
         let color = unsafe { image.hook_entry(found.color, colored as *const () as usize) }
            .map_err(|err| err.to_string())?;
         // SAFETY: as above.
         let _ = COLOR.set(unsafe { std::mem::transmute::<usize, ColorFn>(color) });
         Ok(found)
      });
   match hooked {
      Ok(found) => log::info!(
         "voice tile: hooked the colour @ {:#x} and the paintings @ {:#x} and {:x?}",
         found.color,
         found.paint,
         found.paint_other
      ),
      Err(err) => log::warn!("voice tile: {err}, tiles keep their colours"),
   }
}

/// The alpha that stands for the person at `place`: one of the floats just
/// below 1, which is what a real tile colour has.
fn mark(place: usize) -> f32 {
   f32::from_bits(1.0_f32.to_bits() - 1 - u32::try_from(place).unwrap_or(0))
}

fn marked(alpha: f32) -> Option<u64> {
   let place = 1.0_f32.to_bits().checked_sub(alpha.to_bits())?.checked_sub(1)?;
   MARKED
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .get(usize::try_from(place).ok()?)
      .copied()
}

fn place_of(user: u64) -> Option<usize> {
   let mut marked = MARKED.write().unwrap_or_else(PoisonError::into_inner);
   if let Some(place) = marked.iter().position(|&one| one == user) {
      return Some(place);
   }
   (marked.len() < MOST).then(|| {
      marked.push(user);
      marked.len() - 1
   })
}

unsafe extern "C" fn colored(
   out: *mut u8,
   user: u64,
   third: usize,
   fourth: usize,
   fifth: usize,
   app: usize,
) -> *mut u8 {
   let original = COLOR.get().expect("set before the hook runs");
   // SAFETY: the original's own arguments.
   let ret = unsafe { original(out, user, third, fourth, fifth, app) };
   APP.set(app);
   let _ = panic::catch_unwind(AssertUnwindSafe(|| {
      if !out.is_null()
         && phoenix_runtime::pictures::tile(user).is_some()
         && let Some(place) = place_of(user)
      {
         // SAFETY: the original wrote its colour to `out`.
         unsafe { out.add(ALPHA).cast::<f32>().write_unaligned(mark(place)) };
      }
   }));
   ret
}

unsafe extern "C" fn painted<const WHICH: usize>(
   out: *mut RawDiv,
   color: *const u8,
   div: *mut RawDiv,
   corners: *const f32,
) -> *mut RawDiv {
   // Read first: the original may take what these point at.
   let found = panic::catch_unwind(AssertUnwindSafe(|| {
      if color.is_null() {
         return None;
      }
      // SAFETY: a live colour, and the first of the four corner radii.
      let (radius, alpha) = unsafe {
         let alpha = color.add(ALPHA).cast::<f32>().read_unaligned();
         // The call view rounds its tiles after painting them, and hands none
         // here: the corners Discord gives a tile then.
         let radius = corners.as_ref().copied().filter(|&radius| radius > 0.0);
         (radius.unwrap_or(RADIUS), alpha)
      };
      let url = phoenix_runtime::pictures::tile(marked(alpha)?)?;
      Some((url, radius))
   }))
   .ok()
   .flatten();
   let original = PAINT[WHICH].get().expect("set before the hook runs");
   // SAFETY: the original's own arguments.
   let ret = unsafe { original(out, color, div, corners) };
   let app = APP.get();
   if let Some((url, radius)) = found
      && !out.is_null()
      && app != 0
   {
      let _ = panic::catch_unwind(AssertUnwindSafe(|| {
         gpui::with_app(ptr::with_exposed_provenance_mut::<c_void>(app), || {
            let url = crate::own_pictures::drawn(&url);
            if let Some(mut picture) = gpui::tile_picture(&url, radius) {
               // SAFETY: the original wrote the painted `Div` to `out`, with
               // nothing of the tile's content in it yet.
               unsafe { gpui::push_any(&mut *out, &mut picture) };
            }
         });
      }));
   }
   ret
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_mark_stands_for_one_person_and_looks_opaque() {
      let place = place_of(719_085_334_989_897_750).expect("room");
      let alpha = mark(place);
      assert!(alpha < 1.0 && alpha > 0.999);
      assert_eq!(marked(alpha), Some(719_085_334_989_897_750));
      assert_eq!(marked(1.0), None);
      assert_eq!(marked(0.5), None);
   }
}
