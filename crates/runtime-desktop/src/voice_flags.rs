//! o2cord: shows somebody (yourself) muted or deafened.
//!
//! Discord draws your own voice from this computer's mute and deafen buttons,
//! so what a plugin tells the servers instead never shows on your own row and
//! tile. A plugin says what to show ([`show`]) and both get it.

use std::sync::{
   OnceLock,
   atomic::{
      AtomicU8,
      AtomicU64,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::voice_flags;

/// `badges(out, &state, locally_muted, _) -> out`.
type RowFn = unsafe extern "C" fn(usize, *const State, usize, usize) -> usize;
/// `flags(cx, room, room, user, muted, deafened) -> u64`.
type TileFn = unsafe extern "C" fn(usize, usize, usize, u64, usize, usize) -> u64;

/// A person's voice state as a row holds it, which Discord copies whole.
const SIZE: usize = 0x88;
const USER: usize = 0x48;
const MUTED: usize = 0x71;
const DEAFENED: usize = 0x72;

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct State([u8; SIZE]);

static ROW: OnceLock<RowFn> = OnceLock::new();
static TILE: OnceLock<TileFn> = OnceLock::new();

/// Who is shown differently, 0 for nobody, and how.
static WHO: AtomicU64 = AtomicU64::new(0);
static HOW: AtomicU8 = AtomicU8::new(0);
const MUTE: u8 = 1;
const DEAFEN: u8 = 2;

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let hooked = crate::located::get("voice_flags::voice_flags", || voice_flags::voice_flags(ix))
      .and_then(|found| {
         // SAFETY: the two functions the locator found, whose arguments the
         // detours forward.
         let row = unsafe { image.hook_entry(found.row, row as *const () as usize) }
            .map_err(|err| err.to_string())?;
         // SAFETY: the trampoline keeps the signature.
         let _ = ROW.set(unsafe { std::mem::transmute::<usize, RowFn>(row) });
         // SAFETY: as above.
         let tile = unsafe { image.hook_entry(found.tile, tile as *const () as usize) }
            .map_err(|err| err.to_string())?;
         // SAFETY: as above.
         let _ = TILE.set(unsafe { std::mem::transmute::<usize, TileFn>(tile) });
         Ok(found)
      });
   match hooked {
      Ok(found) => log::info!("voice flags: hooked rows @ {:#x} and tiles @ {:#x}", found.row, found.tile),
      Err(err) => log::warn!("voice flags: {err}, your own voice shows as it is"),
   }
}

/// Shows `user` muted and deafened as told, on top of what they really are.
pub fn show(user: u64, muted: bool, deafened: bool) {
   let how = if muted { MUTE } else { 0 } | if deafened { DEAFEN } else { 0 };
   HOW.store(how, Ordering::Relaxed);
   WHO.store(if how == 0 { 0 } else { user }, Ordering::Release);
   crate::channels::redraw_soon();
   crate::modal::force_redraw();
}

fn how(user: u64) -> u8 {
   if user != 0 && WHO.load(Ordering::Acquire) == user {
      HOW.load(Ordering::Relaxed)
   } else {
      0
   }
}

unsafe extern "C" fn row(out: usize, state: *const State, local: usize, last: usize) -> usize {
   let original = ROW.get().expect("set before the hook runs");
   // SAFETY: a live voice state, `SIZE` bytes long.
   let user = unsafe { state.cast::<u8>().add(USER).cast::<u64>().read_unaligned() };
   let how = how(user);
   if how == 0 {
      // SAFETY: the original's own arguments.
      return unsafe { original(out, state, local, last) };
   }
   // SAFETY: as above. The original only reads its flags, and the copy, which
   // has no destructor, is gone when it returns.
   let mut shown = unsafe { state.cast::<[u8; SIZE]>().read_unaligned() };
   if how & MUTE != 0 {
      shown[MUTED] = 1;
   }
   if how & DEAFEN != 0 {
      shown[DEAFENED] = 1;
   }
   let shown = State(shown);
   // SAFETY: as above.
   unsafe { original(out, &raw const shown, local, last) }
}

unsafe extern "C" fn tile(
   cx: usize,
   room: usize,
   rest: usize,
   user: u64,
   muted: usize,
   deafened: usize,
) -> u64 {
   let original = TILE.get().expect("set before the hook runs");
   let how = how(user);
   let muted = if how & MUTE != 0 { 1 } else { muted };
   let deafened = if how & DEAFEN != 0 { 1 } else { deafened };
   // SAFETY: the original's own arguments, the two flags aside.
   unsafe { original(cx, room, rest, user, muted, deafened) }
}
