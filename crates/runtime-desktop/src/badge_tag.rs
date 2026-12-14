//! o2cord: a rarity tag of our own on a badge.
//!
//! Phoenix knows four rarities and draws each one's name, icon and color on a
//! tag in the badge's details. o2cord's badges can have a category of their own
//! ("First Linux User"), with its own name, color and picture, so those badges
//! get a tag drawn here in the place of Discord's.

use std::{
   cell::Cell,
   collections::HashMap,
   ptr,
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

use crate::gpui::{
   self,
   RawAnyElement,
   gpui_px,
};

/// `fn(out, directory, badge, .., .., window, &mut Context)`, and one to spare.
type DetailsFn =
   unsafe extern "C" fn(usize, usize, usize, usize, usize, usize, usize, usize) -> usize;
/// `fn(out, tag, where it is in the source) -> out`.
type ElementFn = unsafe extern "C" fn(*mut RawAnyElement, usize, usize) -> *mut RawAnyElement;

/// The badges o2cord makes have numbers from here on.
const OURS: u32 = 1_900_000_000;

/// What a tag of ours looks like.
#[derive(Clone)]
pub struct Look {
   pub name:  String,
   /// `0xRRGGBB`.
   pub color: u32,
   /// The address of its picture, or a heart.
   pub icon:  Option<String>,
}

static DETAILS: OnceLock<DetailsFn> = OnceLock::new();
static ELEMENT: OnceLock<ElementFn> = OnceLock::new();
static LOOKS: LazyLock<RwLock<HashMap<u32, Look>>> = LazyLock::new(RwLock::default);

thread_local! {
   /// The badge whose details are being drawn, or 0, and their `&mut App`, which
   /// a picture is made with.
   static DRAWN: Cell<(u32, usize)> = const { Cell::new((0, 0)) };
}

/// Gives the rarity of `badge` a look, or leaves it as Discord has it.
pub fn look(badge: u32, look: Option<Look>) {
   let mut looks = LOOKS.write().unwrap_or_else(PoisonError::into_inner);
   match look.filter(|look| badge >= OURS && !look.name.is_empty() && look.name.len() <= 96) {
      Some(look) => looks.insert(badge, look),
      None => looks.remove(&badge),
   };
}

pub fn install(image: &Image<'static>, ix: &Index<'_>) {
   let located = crate::located::get("profile_theme::badge_tag", || profile_theme::badge_tag(ix));
   let hooked = located.and_then(|found| {
      // SAFETY: both detours take the originals' arguments, and run before
      // Discord's threads reach either place.
      unsafe {
         let element = image
            .hook_call(found.tag, &[], element_detour as *const () as usize)
            .map_err(|err| err.to_string())?;
         let _ = ELEMENT.set(std::mem::transmute::<usize, ElementFn>(element));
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
   fourth: usize,
   fifth: usize,
   window: usize,
   cx: usize,
   eighth: usize,
) -> usize {
   // SAFETY: the badge these details are of, which they read the number of, and
   // their view's context, which starts with the app.
   let drawn = unsafe {
      (
         ptr::with_exposed_provenance::<u32>(badge + BADGE_NUMBER).read_unaligned(),
         ptr::with_exposed_provenance::<usize>(cx).read(),
      )
   };
   let before = DRAWN.replace(drawn);
   let original = DETAILS.get().expect("set before the hook runs");
   // SAFETY: the original's own arguments.
   let drawn = unsafe { original(out, directory, badge, fourth, fifth, window, cx, eighth) };
   DRAWN.set(before);
   drawn
}

unsafe extern "C" fn element_detour(
   out: *mut RawAnyElement,
   tag: usize,
   at: usize,
) -> *mut RawAnyElement {
   let original = ELEMENT.get().expect("set before the hook runs");
   // SAFETY: the original's own arguments. Discord's tag is made even when ours
   // takes its place: that is what uses it up, and an element nobody draws goes
   // away with the frame.
   let made = unsafe { original(out, tag, at) };
   let (badge, app) = DRAWN.get();
   let ours = LOOKS.read().unwrap_or_else(PoisonError::into_inner).get(&badge).cloned();
   if let Some(look) = ours {
      match gpui::with_app(ptr::with_exposed_provenance_mut(app), || pill(&look)) {
         // SAFETY: `out` holds one element.
         Some(pill) => unsafe { out.write(pill) },
         None => log::debug!("badge tag: {} could not be drawn", look.name),
      }
   }
   made
}

/// The label as normal o2cord has it: name and ring in the category's color over
/// a tint of it, its picture before the name.
fn pill(look: &Look) -> Option<RawAnyElement> {
   const ICON_PX: f32 = 12.0;
   const CENTER: u8 = 4;
   const NOWRAP: u8 = 1;
   let color = gpui::argb_to_hsla(0xff00_0000 | look.color);
   let [h, s, l, _] = color;
   let mut icon = match &look.icon {
      Some(url) => {
         let moving = url.ends_with(".gif");
         gpui::picture_any(&crate::own_pictures::drawn(url), ICON_PX, ICON_PX, moving)?
      },
      None => gpui::svg_any("icons/Heart.svg", gpui_px(ICON_PX), color)?,
   };
   let mut name = gpui::str_to_any(&look.name.to_uppercase())?;
   let mut pill = gpui::h_row(4.0, false)?;
   gpui::style_div(&mut pill, |style| {
      style.solid_background([h, s, l, 0.16]);
      style.lengths(&style.at.border_widths, gpui_px(1.5));
      style.hsla(style.at.border_color, color);
      style.lengths(&style.at.corner_radii, gpui_px(10.0));
      style.pad_xy(7.0, 1.0);
      style.set(style.at.align_items, CENTER);
      style.float(style.at.flex_shrink, 0.0);
      style.hsla(style.at.text_color, color);
      style.length(style.at.font_size, gpui_px(12.0));
      style.length(style.at.line_height, gpui_px(16.0));
      style.set(style.at.white_space, NOWRAP);
      if let Some(weight) = style.at.font_weight {
         style.float(weight, 700.0);
      }
   });
   (gpui::push_any(&mut pill, &mut icon) && gpui::push_any(&mut pill, &mut name)).then_some(())?;
   gpui::div_any(pill)
}
