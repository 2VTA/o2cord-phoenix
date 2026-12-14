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
   cell::Cell,
   ptr,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
   },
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
/// Which of the profiles it is, the row of the table of widths its render
/// reads: 300, 600, 962 and 400 wide.
const KIND: usize = 0x72;
const POPOUT: u8 = 0;
const WINDOW: u8 = 1;
const WIDE_WINDOW: u8 = 2;

/// Two switches of the surface. The profile beside a direct message is as wide as
/// the mini profile and has the first of these on; the mini one has the second.
const BESIDE_CHAT: usize = 0x6d;
const FLOATING: usize = 0x6e;

/// The card o2cord's editor places a picture on, as `frame.tsx` has it.
const CARD: f32 = 640.0 / 300.0;

/// The looks of profiles met so far, for the log.
static LOOKS: Mutex<Vec<[u8; 8]>> = Mutex::new(Vec::new());

static ORIGINAL: OnceLock<RenderFn> = OnceLock::new();

/// The banner's color, as its render reads it: four `f32`, the last one how
/// solid it is.
const FILL: usize = 0x50;

type FillFn = unsafe extern "C" fn(usize, usize, usize, usize) -> usize;

static FILL_ORIGINAL: OnceLock<FillFn> = OnceLock::new();

thread_local! {
   /// Whether the profile being drawn has a picture behind it. A surface
   /// renders just before what is on it.
   static PICTURED: Cell<bool> = const { Cell::new(false) };
}

/// Phoenix fills the banner with a color even under a see-through picture:
/// over a profile's picture that color is made see-through too.
fn install_fill(image: &Image<'static>, ix: &Index<'_>) {
   let located = crate::located::get("profile_theme::banner_color", || {
      profile_theme::banner_color(ix)
   });
   let hooked = located.and_then(|render| {
      // SAFETY: the banner color's render, whose arguments the detour forwards
      // unchanged.
      let original = unsafe { image.hook_entry(render, fill_detour as *const () as usize) }
         .map_err(|err| err.to_string())?;
      // SAFETY: the trampoline keeps the render's signature.
      let _ = FILL_ORIGINAL.set(unsafe { std::mem::transmute::<usize, FillFn>(original) });
      Ok(render)
   });
   match hooked {
      Ok(render) => log::info!("profile background: hooked the banner color @ {render:#x}"),
      Err(err) => log::warn!("profile background: {err}, banners keep their color"),
   }
}

unsafe extern "C" fn fill_detour(out: usize, this: usize, window: usize, cx: usize) -> usize {
   if PICTURED.get() {
      // SAFETY: the live component this render was called on.
      unsafe {
         let color = ptr::with_exposed_provenance_mut::<[f32; 4]>(this + FILL);
         let [hue, saturation, lightness, _] = color.read_unaligned();
         color.write_unaligned([hue, saturation, lightness, 0.0]);
      }
   }
   let original = FILL_ORIGINAL.get().expect("set before the hook runs");
   // SAFETY: the original's own arguments.
   unsafe { original(out, this, window, cx) }
}

pub fn install(image: &Image<'static>, ix: &Index<'_>) {
   install_fill(image, ix);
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
   // SAFETY: the component, and the window and app of this render.
   #[cfg(windows)]
   let _ = panic::catch_unwind(AssertUnwindSafe(|| unsafe {
      note_look(surface);
      // As every o2cord: a song is for the mini profile somebody opened, not for
      // the profile that comes with a direct message, nor the big window.
      if mini(surface)
         && let Some([primary, secondary]) = colors(surface)
      {
         crate::profile_song::drawn([primary, secondary], window, cx);
      }
   }));
   let original = ORIGINAL.get().expect("set before the hook runs");
   // SAFETY: the original's own arguments.
   unsafe { original(out, surface, window, cx) }
}

/// Whether the surface at `surface` is a mini profile, the one opened by pressing
/// somebody.
unsafe fn mini(surface: *const u8) -> bool {
   // SAFETY: a live component; the bytes are ones its render reads.
   let [kind, beside_chat, floating] =
      unsafe { [KIND, BESIDE_CHAT, FLOATING].map(|at| surface.add(at).read()) };
   kind == POPOUT && beside_chat == 0 && floating == 1
}

/// Notes in the log how each sort of profile is drawn, once each.
unsafe fn note_look(surface: *const u8) {
   // SAFETY: a live component, which is longer than this.
   let look = unsafe { surface.add(0x6c).cast::<[u8; 8]>().read_unaligned() };
   let mut looks = LOOKS.lock().unwrap_or_else(PoisonError::into_inner);
   if looks.len() < 32 && !looks.contains(&look) {
      looks.push(look);
      log::info!("profile background: a profile drawn as {look:02x?}");
   }
}

/// The two colors of the surface at `surface`, when it has them.
unsafe fn colors(surface: *const u8) -> Option<[u32; 2]> {
   // SAFETY: a live component; the field is the one its render reads.
   let [set, primary, secondary] = unsafe { surface.add(COLORS).cast::<[u32; 3]>().read_unaligned() };
   (set == 1).then_some([primary, secondary])
}

/// Puts the picture first in the content of the surface at `surface`.
unsafe fn draw(surface: *mut u8, cx: usize) {
   PICTURED.set(false);
   // SAFETY: a live component.
   let Some([primary, secondary]) = (unsafe { colors(surface) }) else {
      return;
   };
   let Some(found) = phoenix_runtime::pictures::background(primary, secondary) else {
      return;
   };
   // SAFETY: the component's `Vec<AnyElement>`, taken by its render after this.
   let [room, at, count] = unsafe { surface.add(CONTENT).cast::<[usize; 3]>().read_unaligned() };
   if count >= room || room > 64 {
      log::warn!("profile background: no room for the picture ({count} of {room})");
      return;
   }
   // The same as every o2cord does it (`applyFrame` and `applyFullWindowPicture`
   // of `profileTheme`): the place somebody chose is for the small card, and the
   // big window is filled from the top, the wide one from a bit below it.
   // SAFETY: a live component; the byte is the one its render reads.
   let (zoom, spot, place) = match unsafe { surface.add(KIND).read() } {
      WINDOW => (1.0, [50.0, 0.0], gpui::Place::Cover),
      WIDE_WINDOW => (1.0, [50.0, 30.0], gpui::Place::Cover),
      #[expect(clippy::float_cmp, reason = "exactly what a picture never placed has")]
      _ if found.zoom == 1.0 && found.at == [50.0; 2] => (1.0, [50.0; 2], gpui::Place::Cover),
      _ => (found.zoom, found.at, gpui::Place::Card(CARD)),
   };
   let picture = gpui::with_app(ptr::with_exposed_provenance_mut(cx), || {
      gpui::backdrop_any(&crate::own_pictures::drawn(&found.url), &gpui::Backdrop {
         shape: crate::own_pictures::shape(&found.url),
         zoom,
         at: spot,
         place,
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
      PICTURED.set(true);
   }
}
