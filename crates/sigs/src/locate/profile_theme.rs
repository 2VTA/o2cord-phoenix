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
      Func,
      Index,
      Isa,
      Op,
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
   let only_closures = |func: &Func<'_>| {
      let callers = func.callers();
      callers.iter().count() >= 2 && callers.iter().all(|caller| caller.size() <= CLOSURE)
   };
   // Of those, the render is the one only render closures call.
   let render = match ix.text(b"widthbannerSrcbackgroundColorcutout")[..] {
      [at] => ix
         .loaders(at..at + 1)
         .filter(only_closures)
         .one("BaseUserProfileBanner::render")?,
      // 2.0.101652 names them apart. The render names its source file.
      _ => ix
         .source("features_ui/profile_banner.rs")
         .filter(only_closures)
         .one("BaseUserProfileBanner::render")?,
   };
   Ok(render.start)
}

/// What draws a badge's details, and the tag in it that names its rarity.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct BadgeTag {
   /// `fn(out, badge directory, badge, ...)`.
   pub details: usize,
   /// Their one call of `fn(out: &mut AnyElement, tag: &mut Tag, at)`, which
   /// makes the rarity tag an element.
   pub tag:     usize,
}

/// Where a badge keeps its number, read by its details.
pub const BADGE_NUMBER: usize = 0x198;

/// The rarity tag is the one function loading the name of the highest rarity,
/// and only the badge's details call it.
pub fn badge_tag(ix: &Index<'_>) -> Found<BadgeTag> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let names = ix.text(b"MythicBADGE_DIRECTORY_RARITY_MYTHIC");
   let [at] = names[..] else {
      return Err(format!("the highest rarity's name is in {} places", names.len()));
   };
   let tag = ix.loaders(at..at + 1).one("the rarity tag")?;
   let details = tag.callers().one("the badge's details")?;
   let steps = details.steps();
   let reads = steps.iter().any(|step| {
      matches!(step.op, Op::Load { offset, size: 4, .. } if offset == BADGE_NUMBER as isize)
   });
   if !reads {
      return Err("the badge's details read no number where it is expected".to_owned());
   }
   // what is made is made an element next, in the block after the call
   let calls: Vec<_> = steps
      .iter()
      .filter_map(|step| match step.op {
         Op::Call(to) => Some((step.at, to)),
         _ => None,
      })
      .collect();
   let made: Vec<_> = calls.windows(2).filter(|pair| pair[0].1 == tag.start).collect();
   let [&[_, (element, _)]] = made[..] else {
      return Err(format!("the details make {} rarity tags", made.len()));
   };
   Ok(BadgeTag { details: details.start, tag: element })
}
