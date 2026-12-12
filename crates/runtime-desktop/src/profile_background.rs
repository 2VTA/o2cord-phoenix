//! o2cord: a picture behind a profile.
//!
//! Every profile (popout, side panel, full) is drawn on a
//! `ProfileThemeSurface`: the profile's two colors as a gradient, with the
//! profile's content on it. The component keeps the content and the colors
//! apart until it renders, so a picture put first in the content is drawn over
//! the gradient and under everything else. A plugin marks whose profile it is
//! through the colors ([`phoenix_runtime::pictures::background`]).

use std::{
   panic::{
      self,
      AssertUnwindSafe,
   },
   ptr,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_sigs::{
   index::Index,
   locate::profile_theme,
};

use crate::gpui::{
   self,
   RawAnyElement,
};

type RenderFn = unsafe extern "C" fn(*mut RawAnyElement, *mut u8, usize, usize) -> *mut RawAnyElement;

/// `ProfileThemeSurface`, as its render reads it: the content, a
/// `Vec<AnyElement>` as `(capacity, pointer, length)`, and
/// `Option<(primary, secondary)>`.
const CONTENT: usize = 0x00;
const COLORS: usize = 0x60;

/// How far the picture is darkened, for the text on it to be readable.
const SHADE: f32 = 0.2;

static ORIGINAL: OnceLock<RenderFn> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &Index<'_>) {
   let located = crate::located::get("profile_theme::profile_theme", || {
      profile_theme::profile_theme(ix)
   });
   let hooked = located.and_then(|render| {
      // SAFETY: `render` is `ProfileThemeSurface::render`, whose arguments the
      // detour forwards unchanged.
      let original = unsafe { image.hook_entry(render, detour as *const () as usize) }
         .map_err(|err| err.to_string())?;
      // SAFETY: the trampoline keeps the render's signature.
      let _ = ORIGINAL.set(unsafe { std::mem::transmute::<usize, RenderFn>(original) });
      Ok(render)
   });
   match hooked {
      Ok(render) => log::info!("profile background: hooked the profile surface @ {render:#x}"),
      Err(err) => log::warn!("profile background: {err}, profiles keep their colors"),
   }
}

unsafe extern "C" fn detour(
   out: *mut RawAnyElement,
   surface: *mut u8,
   window: usize,
   cx: usize,
) -> *mut RawAnyElement {
   // SAFETY: the component, owned by this call.
   let _ = panic::catch_unwind(AssertUnwindSafe(|| unsafe { draw(surface, cx) }));
   let original = ORIGINAL.get().expect("set before the hook runs");
   // SAFETY: the original's own arguments.
   unsafe { original(out, surface, window, cx) }
}

/// Puts the picture first in the content of the surface at `surface`.
unsafe fn draw(surface: *mut u8, cx: usize) {
   // SAFETY: a live component; the fields are the ones its render reads.
   let [set, primary, secondary] = unsafe { surface.add(COLORS).cast::<[u32; 3]>().read_unaligned() };
   if set != 1 {
      return;
   }
   let Some(found) = phoenix_runtime::pictures::background(primary, secondary) else {
      return;
   };
   // SAFETY: the component's `Vec<AnyElement>`, taken by its render after this.
   let [room, at, count] = unsafe { surface.add(CONTENT).cast::<[usize; 3]>().read_unaligned() };
   if count >= room || room > 64 {
      log::warn!("profile background: no room for the picture ({count} of {room})");
      return;
   }
   let picture = gpui::with_app(ptr::with_exposed_provenance_mut(cx), || {
      gpui::backdrop_any(&found.url, &gpui::Backdrop {
         shape: phoenix_runtime::pictures::shape(&found.url),
         zoom:  found.zoom,
         at:    found.at,
         shade: SHADE,
      })
   });
   let Some(picture) = picture else { return };
   let content = ptr::with_exposed_provenance_mut::<RawAnyElement>(at);
   // SAFETY: the vector has room for one more, so its elements move up by one
   // and the first slot takes the picture, which the vector then owns.
   unsafe {
      ptr::copy(content, content.add(1), count);
      content.write(picture);
      surface.add(CONTENT).cast::<usize>().add(2).write_unaligned(count + 1);
   }
}
