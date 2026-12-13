//! o2cord: how opaque nameplates are. Phoenix draws them at 40% to 60% until
//! they are pointed at; a plugin can ask for more
//! ([`phoenix_runtime::pictures::nameplate_opacity`]).

use std::{
   cell::Cell,
   ptr,
   slice,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::nameplate;

/// `fn(place, dimmed, pointed) -> f32`.
type OpacityFn = unsafe extern "C" fn(u32, u32, u32) -> f32;

/// `opacity(element, value) -> element`.
type SetFn = unsafe extern "C" fn(usize, f32) -> usize;

/// The member list's nameplate, `fn(self, pointed, id, window, cx, height, app)`;
/// `self` begins with the picture's address (a tag, pointer, length).
type RowFn = unsafe extern "C" fn(usize, usize, usize, usize, usize, f32, usize) -> usize;

/// `with_alpha(out, color, alpha) -> out`.
type FadeFn = unsafe extern "C" fn(usize, usize, f32) -> usize;

static ROW: OnceLock<RowFn> = OnceLock::new();
static FADE: OnceLock<FadeFn> = OnceLock::new();
static DIM: OnceLock<SetFn> = OnceLock::new();
static ORIGINAL: OnceLock<OpacityFn> = OnceLock::new();
static SET: OnceLock<SetFn> = OnceLock::new();

thread_local! {
   /// Whether the member row being drawn shows one of our pictures.
   static OURS: Cell<bool> = const { Cell::new(false) };
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   install_account(image, ix);
   install_member_row(image, ix);
   let site = match crate::located::get("nameplate::opacity", || nameplate::opacity(ix)) {
      Ok(site) => site,
      Err(err) => {
         log::warn!("nameplate opacity: {err}, nameplates stay as Discord draws them");
         return;
      },
   };
   // SAFETY: runs before Discord's threads; `detour` has the function's ABI.
   let original = unsafe {
      crate::hook_call::<OpacityFn>(image, site, detour as *const () as usize, "nameplate opacity")
   };
   if let Some(original) = original {
      let _ = ORIGINAL.set(original);
      log::info!("nameplate opacity: hooked @ {site:#x}");
   }
}

/// The member list draws nameplates itself: the picture at 60% until pointed
/// at, its left faded to 30%. Ours are shown whole.
fn install_member_row(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let row = crate::located::get("nameplate::member_row", || nameplate::member_row(ix)).and_then(|row| {
      // SAFETY: the row's plate, whose arguments the detour forwards.
      let original = unsafe { image.hook_entry(row, row_detour as *const () as usize) }
         .map_err(|err| err.to_string())?;
      // SAFETY: the trampoline keeps the function's signature.
      let _ = ROW.set(unsafe { std::mem::transmute::<usize, RowFn>(original) });
      Ok(row)
   });
   match row {
      Ok(row) => log::info!("nameplate opacity: hooked the member list's @ {row:#x}"),
      Err(err) => {
         log::warn!("nameplate opacity: {err}, the member list's stay as Discord draws them");
         return;
      },
   }
   match crate::located::get("nameplate::member_opacity", || nameplate::member_opacity(ix)) {
      // SAFETY: runs before Discord's threads; `dim_detour` has `opacity`'s ABI.
      Ok(site) => {
         if let Some(original) = unsafe {
            crate::hook_call::<SetFn>(image, site, dim_detour as *const () as usize, "nameplate dim")
         } {
            let _ = DIM.set(original);
            log::info!("nameplate opacity: hooked the member list's picture @ {site:#x}");
         }
      },
      Err(err) => log::warn!("nameplate opacity: {err}, the member list's pictures stay dim"),
   }
   let site = match crate::located::get("nameplate::member_fade", || nameplate::member_fade(ix)) {
      Ok(site) => site,
      Err(err) => {
         log::warn!("nameplate opacity: {err}, the member list keeps its fade");
         return;
      },
   };
   // SAFETY: runs before Discord's threads; `fade_detour` has the function's ABI.
   let original = unsafe {
      crate::hook_call::<FadeFn>(image, site, fade_detour as *const () as usize, "nameplate fade")
   };
   if let Some(original) = original {
      let _ = FADE.set(original);
      log::info!("nameplate opacity: hooked the member list's fade @ {site:#x}");
   }
}

/// Whether the address at `picture` is one of our pictures: the shop's, with a
/// number a plugin was given.
///
/// # Safety
/// `picture` is a live shared string.
unsafe fn ours(picture: usize) -> bool {
   // SAFETY: the caller's string.
   let (data, length) = unsafe {
      if ptr::with_exposed_provenance::<u8>(picture).read() == 0xFF {
         return false;
      }
      (
         ptr::with_exposed_provenance::<*const u8>(picture + 8).read(),
         ptr::with_exposed_provenance::<usize>(picture + 16).read(),
      )
   };
   if data.is_null() || !(8..=512).contains(&length) {
      return false;
   }
   // A shared string keeps its text after the two counts, 16 bytes; one built
   // into Discord starts at the pointer.
   // SAFETY: `length` bytes of text follow one of the two, and both stay inside
   // the allocation.
   let url = unsafe {
      let start = if slice::from_raw_parts(data, 8) == b"https://" { data } else { data.add(16) };
      slice::from_raw_parts(start, length)
   };
   std::str::from_utf8(url)
      .ok()
      .and_then(|url| url.split_once("/collectibles-shop/"))
      .and_then(|(_, rest)| rest.split('/').next()?.parse().ok())
      .is_some_and(|number| phoenix_runtime::pictures::of(number).is_some())
}

unsafe extern "C" fn row_detour(
   this: usize,
   pointed: usize,
   id: usize,
   window: usize,
   cx: usize,
   height: f32,
   app: usize,
) -> usize {
   // SAFETY: the plate's own data, which starts with its picture.
   let mine = unsafe { ours(this) };
   OURS.set(mine);
   // SAFETY: the original's own arguments.
   let row = unsafe { ROW.wait()(this, pointed, id, window, cx, height, app) };
   OURS.set(false);
   row
}

extern "C" fn dim_detour(element: usize, own: f32) -> usize {
   let own = if OURS.get() {
      own.max(phoenix_runtime::pictures::nameplate_opacity())
   } else {
      own
   };
   // SAFETY: Discord's own function with its own element.
   unsafe { DIM.wait()(element, own) }
}

extern "C" fn fade_detour(out: usize, color: usize, alpha: f32) -> usize {
   let alpha = if OURS.get() {
      alpha.max(phoenix_runtime::pictures::nameplate_opacity())
   } else {
      alpha
   };
   // SAFETY: Discord's own function with its own arguments.
   unsafe { FADE.wait()(out, color, alpha) }
}

/// The user's own nameplate, under the channel list.
fn install_account(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let site = match crate::located::get("nameplate::account_opacity", || {
      nameplate::account_opacity(ix)
   }) {
      Ok(site) => site,
      Err(err) => {
         log::warn!("nameplate opacity: {err}, the user's own stays as Discord draws it");
         return;
      },
   };
   // SAFETY: runs before Discord's threads; `account_detour` has `opacity`'s ABI.
   let original = unsafe {
      crate::hook_call::<SetFn>(
         image,
         site,
         account_detour as *const () as usize,
         "account nameplate opacity",
      )
   };
   if let Some(original) = original {
      let _ = SET.set(original);
      log::info!("nameplate opacity: hooked the user's own @ {site:#x}");
   }
}

extern "C" fn account_detour(element: usize, own: f32) -> usize {
   // SAFETY: Discord's own function with its own element.
   unsafe { SET.wait()(element, own.max(phoenix_runtime::pictures::nameplate_opacity())) }
}

extern "C" fn detour(place: u32, dimmed: u32, pointed: u32) -> f32 {
   // SAFETY: Discord's own function with its own arguments.
   let own = unsafe { ORIGINAL.wait()(place, dimmed, pointed) };
   own.max(phoenix_runtime::pictures::nameplate_opacity())
}
