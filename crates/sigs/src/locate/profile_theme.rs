//! o2cord: locates the render of `ProfileThemeSurface`, the box every profile
//! is drawn on, for a picture behind it.
//!
//! GPUI draws a component through a render closure per way of caching it, each
//! its own copy of the same few instructions: take the component, call its
//! `render`, keep the element. So the render is the one function naming its
//! source file which only such closures call, each called by nothing but its
//! own `call_once` beside it in the vtable.

use crate::{
   Found,
   index::{
      Index,
      Isa,
   },
};

/// Upper bound on a render closure's size (106 and 167 bytes on Windows).
const CLOSURE: usize = 0x140;

/// `ProfileThemeSurface::render`, `fn(out, self, window, cx)`.
pub fn profile_theme(ix: &Index<'_>) -> Found<usize> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let render = ix
      .source("features_ui/profile_theme.rs")
      .filter(|func| {
         let callers = func.callers();
         callers.iter().count() >= 2
            && callers
               .iter()
               .all(|caller| caller.size() <= CLOSURE && caller.callers().iter().count() <= 1)
      })
      .one("ProfileThemeSurface::render")?;
   Ok(render.start)
}

/// `BaseUserProfileBanner::render`, `fn(out, self, window, cx)`: the one
/// function naming the banner's `bannerSrc` and `backgroundColor`.
pub fn banner_color(ix: &Index<'_>) -> Found<usize> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   // The names lie together, and the code loads exactly where they start.
   let names = ix.text(b"widthbannerSrcbackgroundColorcutout");
   let [at] = names[..] else {
      return Err(format!("the banner's names are in {} places", names.len()));
   };
   // Of those, the render is the one only render closures call.
   let render = ix
      .loaders(at..at + 1)
      .filter(|func| {
         let callers = func.callers();
         callers.iter().count() >= 2 && callers.iter().all(|caller| caller.size() <= CLOSURE)
      })
      .one("BaseUserProfileBanner::render")?;
   Ok(render.start)
}
