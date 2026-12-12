//! o2cord: how opaque nameplates are. Phoenix draws them at 40% to 60% until
//! they are pointed at; a plugin can ask for more
//! ([`phoenix_runtime::pictures::nameplate_opacity`]).

use std::sync::OnceLock;

use phoenix_hook::image::Image;
use phoenix_sigs::locate::nameplate;

/// `fn(place, dimmed, pointed) -> f32`.
type OpacityFn = unsafe extern "C" fn(u32, u32, u32) -> f32;

/// `opacity(element, value) -> element`.
type SetFn = unsafe extern "C" fn(usize, f32) -> usize;

static ORIGINAL: OnceLock<OpacityFn> = OnceLock::new();
static SET: OnceLock<SetFn> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   install_account(image, ix);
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
