//! o2cord: a name of our own on a badge's rarity tag.
//!
//! Phoenix knows four rarities and draws each one's name, icon and color on a
//! tag in the badge's details. o2cord's badges can have a category of their own
//! ("First Linux User"), so for those the tag's text and color are changed after
//! Discord makes it. The tag only gets the rarity, so the badge it is for comes
//! from the details around it.

use std::{
   cell::Cell,
   collections::HashMap,
   sync::{
      LazyLock,
      OnceLock,
      PoisonError,
      RwLock,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::{
   index::Index,
   locate::profile_theme::{
      self,
      BADGE_NUMBER,
   },
};

use crate::gpui::SharedString;

/// `fn(out, directory, badge, window, cx, ...)`: three more on the stack, and one
/// to spare.
type DetailsFn =
   unsafe extern "C" fn(usize, usize, usize, usize, usize, usize, usize, usize) -> usize;
type TagFn = unsafe extern "C" fn(*mut u8, u8) -> *mut u8;

/// The tag as it is made: its text, and which of the kinds of tag it is.
const TEXT: usize = 0x280;
const KIND: usize = 0x29e;
/// The kinds of the four rarities, and the red one.
const RARITIES: std::ops::RangeInclusive<u8> = 9..=12;
const CRITICAL: u8 = 4;

/// The badges o2cord makes have numbers from here on.
const OURS: u32 = 1_900_000_000;

static DETAILS: OnceLock<DetailsFn> = OnceLock::new();
static TAG: OnceLock<TagFn> = OnceLock::new();
static NAMES: LazyLock<RwLock<HashMap<u32, String>>> = LazyLock::new(RwLock::default);

thread_local! {
   /// The badge whose details are being drawn, or 0.
   static DRAWN: Cell<u32> = const { Cell::new(0) };
}

/// Names the rarity of `badge`, or leaves it as Discord has it.
pub fn name(badge: u32, name: Option<String>) {
   let mut names = NAMES.write().unwrap_or_else(PoisonError::into_inner);
   match name.filter(|name| badge >= OURS && !name.is_empty() && name.len() <= 64) {
      Some(name) => names.insert(badge, name),
      None => names.remove(&badge),
   };
}

pub fn install(image: &Image<'static>, ix: &Index<'_>) {
   let located = crate::located::get("profile_theme::badge_tag", || profile_theme::badge_tag(ix));
   let hooked = located.and_then(|found| {
      // SAFETY: both detours forward the arguments unchanged, and run before
      // Discord's threads reach either function.
      unsafe {
         let tag = image
            .hook_entry(found.tag, tag_detour as *const () as usize)
            .map_err(|err| err.to_string())?;
         let _ = TAG.set(std::mem::transmute::<usize, TagFn>(tag));
         let details = image
            .hook_entry(found.details, details_detour as *const () as usize)
            .map_err(|err| err.to_string())?;
         let _ = DETAILS.set(std::mem::transmute::<usize, DetailsFn>(details));
      }
      Ok(found)
   });
   match hooked {
      Ok(found) => log::info!("badge tag: hooked @ {:#x}", found.tag),
      Err(err) => log::warn!("badge tag: {err}, badges keep Discord's rarities"),
   }
}

unsafe extern "C" fn details_detour(
   out: usize,
   directory: usize,
   badge: usize,
   window: usize,
   fifth: usize,
   sixth: usize,
   seventh: usize,
   eighth: usize,
) -> usize {
   // SAFETY: the badge these details are of, which they read the number of.
   let number = unsafe { std::ptr::with_exposed_provenance::<u32>(badge + BADGE_NUMBER).read_unaligned() };
   let before = DRAWN.replace(number);
   let original = DETAILS.get().expect("set before the hook runs");
   // SAFETY: the original's own arguments.
   let drawn = unsafe { original(out, directory, badge, window, fifth, sixth, seventh, eighth) };
   DRAWN.set(before);
   drawn
}

unsafe extern "C" fn tag_detour(out: *mut u8, rarity: u8) -> *mut u8 {
   let original = TAG.get().expect("set before the hook runs");
   // SAFETY: the original's own arguments.
   let made = unsafe { original(out, rarity) };
   let badge = DRAWN.get();
   if badge < OURS {
      return made;
   }
   let names = NAMES.read().unwrap_or_else(PoisonError::into_inner);
   let Some(name) = names.get(&badge) else {
      return made;
   };
   // SAFETY: the tag just made in `out`; its kind says it is laid out as expected.
   // The text it had is Discord's own name of a rarity: not freed, at most a few
   // bytes while the details are open.
   unsafe {
      if RARITIES.contains(&out.add(KIND).read()) {
         out.add(TEXT).cast::<SharedString>().write_unaligned(SharedString::from_str(name));
         out.add(KIND).write(CRITICAL);
      }
   }
   made
}
