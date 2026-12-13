//! o2cord: your own pictures on the window's minimize, maximize and close buttons, for
//! `phoenix.ui.windowButtons`.

use std::{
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
use phoenix_sigs::locate::window_controls;

use crate::gpui::{
   self,
   RawDiv,
};

type RowFn = unsafe extern "C" fn(*mut u8, usize, usize, f32, *mut c_void) -> *mut u8;
type ButtonFn =
   unsafe extern "C" fn(*mut RawDiv, usize, *const u8, usize, *const u8, usize, u8) -> *mut RawDiv;

static ROW: OnceLock<RowFn> = OnceLock::new();
static BUTTON: OnceLock<ButtonFn> = OnceLock::new();

/// What a plugin asked for. An empty address leaves Discord's own icon.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct Look {
   pub minimize: String,
   pub maximize: String,
   pub close:    String,
   /// Pixels a side.
   pub size:     f32,
   /// How much larger under the mouse, 1 for as large.
   pub hover:    f32,
   /// Pixels down.
   pub offset:   f32,
   /// Whether they are a little see-through until the mouse is over them.
   pub dim:      bool,
}

static LOOK: RwLock<Option<Look>> = RwLock::new(None);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let hooked = crate::located::get("window_controls::window_controls", || {
      window_controls::window_controls(ix)
   })
   .and_then(|found| {
      // SAFETY: the two functions the locator found, whose arguments the detours forward.
      let button = unsafe { image.hook_entry(found.button, button as *const () as usize) }
         .map_err(|err| err.to_string())?;
      // SAFETY: the trampoline keeps the signature.
      let _ = BUTTON.set(unsafe { std::mem::transmute::<usize, ButtonFn>(button) });
      // SAFETY: as above.
      let row = unsafe { image.hook_entry(found.row, row as *const () as usize) }
         .map_err(|err| err.to_string())?;
      // SAFETY: as above.
      let _ = ROW.set(unsafe { std::mem::transmute::<usize, RowFn>(row) });
      Ok(found)
   });
   match hooked {
      Ok(found) => log::info!("window buttons: hooked @ {:#x} and {:#x}", found.row, found.button),
      Err(err) => log::warn!("window buttons: {err}, they keep Discord's icons"),
   }
}

/// Puts `look` on the buttons, or Discord's own icons back. Returns whether this build can.
pub fn set(look: Option<Look>) -> bool {
   *LOOK.write().unwrap_or_else(PoisonError::into_inner) = look;
   crate::modal::force_redraw();
   ROW.get().is_some()
}

unsafe extern "C" fn row(
   out: *mut u8,
   second: usize,
   maximized: usize,
   height: f32,
   app: *mut c_void,
) -> *mut u8 {
   let original = ROW.get().expect("set before the hook runs");
   // The pictures of the three need the app.
   // SAFETY: the original's own arguments.
   gpui::with_app(app, || unsafe { original(out, second, maximized, height, app) })
}

unsafe extern "C" fn button(
   out: *mut RawDiv,
   second: usize,
   id: *const u8,
   id_len: usize,
   svg: *const u8,
   svg_len: usize,
   kind: u8,
) -> *mut RawDiv {
   let original = BUTTON.get().expect("set before the hook runs");
   let picture = panic::catch_unwind(|| {
      let look = LOOK.read().unwrap_or_else(PoisonError::into_inner);
      let look = look.as_ref()?;
      let from = match kind {
         1 => &look.close,
         2 => &look.maximize,
         _ => &look.minimize,
      };
      (!from.is_empty()).then(|| picture(look, from, kind)).flatten()
   })
   .ok()
   .flatten();
   // Nothing in place of Discord's own icon, which keeps its room.
   let nothing = picture.as_ref().and_then(|_| {
      crate::icons::register("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"></svg>")
   });
   let (Some(mut picture), Some(nothing)) = (picture, nothing) else {
      // SAFETY: the original's own arguments.
      return unsafe { original(out, second, id, id_len, svg, svg_len, kind) };
   };
   // SAFETY: as above, with the path of another icon, which lives as long as the program.
   let ret =
      unsafe { original(out, second, id, id_len, nothing.as_ptr(), nothing.len(), kind) };
   if !out.is_null() {
      let _ = panic::catch_unwind(AssertUnwindSafe(|| {
         let size = gpui::layout().map_or(0, |layout| layout.div.size);
         if size == 0 || size > size_of::<RawDiv>() {
            return;
         }
         let mut div = RawDiv::zeroed();
         // SAFETY: the original wrote the button's `Div` of `size` bytes to `out`. It moves out
         // and back.
         unsafe {
            ptr::copy_nonoverlapping(out.cast::<u8>(), div.as_mut_ptr(), size);
            gpui::push_any(&mut div, &mut picture);
            ptr::copy_nonoverlapping(div.as_mut_ptr(), out.cast::<u8>(), size);
         }
      }));
   }
   ret
}

/// The picture in the middle of the button it goes in, over its whole area.
fn picture(look: &Look, from: &str, kind: u8) -> Option<gpui::RawAnyElement> {
   let size = look.size.clamp(8.0, 58.0);
   let large = size * look.hover.clamp(1.0, 1.7);
   let mut holder = gpui::filling()?;
   let mut image = gpui::raw_div()?;
   gpui::style_div(&mut image, |s| {
      s.lengths(&s.at.size, gpui::gpui_px(size));
      s.float(s.at.flex_shrink, 0.0);
      s.length(s.at.inset[0], gpui::gpui_px(look.offset.clamp(-12.0, 12.0)));
      if look.dim {
         s.float(s.at.opacity, 0.72);
      }
   });
   gpui::hover_style(&mut image, &format!("o2cord-window-button-{kind}"), |s| {
      s.lengths(&s.at.size, gpui::gpui_px(large));
      s.float(s.at.opacity, 1.0);
   });
   let mut drawn = gpui::contained_any(&crate::own_pictures::drawn(from))?;
   gpui::push_any(&mut image, &mut drawn);
   let mut image = gpui::div_any(image)?;
   gpui::push_any(&mut holder, &mut image);
   gpui::div_any(holder)
}
