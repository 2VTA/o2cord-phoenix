//! o2cord: locates how opaque a nameplate is drawn, to let people raise it.
//!
//! `Nameplate::render` asks one small function, which calls nothing and picks
//! one of a few constants from where the nameplate is and whether it is pointed
//! at: 0.4 or 0.6 at rest, up to 1.0.

use crate::{
   Found,
   index::{
      Index,
      Isa,
      Op,
   },
};

/// Bounds on the function's size (97 bytes on Windows x86-64).
const SIZE: std::ops::RangeInclusive<usize> = 0x30..=0xC0;

/// The values at rest, and fully opaque.
const VALUES: [f32; 3] = [0.4, 0.6, 1.0];

/// The call to `fn(place: u8, dimmed: bool, pointed: bool) -> f32` in
/// `Nameplate::render`.
pub fn opacity(ix: &Index<'_>) -> Found<usize> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let mut sites = Vec::new();
   for func in ix.source("features_ui/nameplate.rs").iter() {
      for step in func.steps() {
         if let Op::Call(callee) = step.op
            && picks_opacity(ix, callee)
            && super::rows::hookable(ix, &step)
         {
            sites.push(step.at);
         }
      }
   }
   crate::only(sites, "nameplate opacity call")
}

/// The call to `opacity(element, 0.4) -> element` in the account panel under
/// the channel list, which draws its own nameplate.
pub fn account_opacity(ix: &Index<'_>) -> Found<usize> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let mut sites = Vec::new();
   for func in ix.literal(b"plate-video").iter() {
      let steps = func.steps();
      for (at, step) in steps.iter().enumerate() {
         if !matches!(step.op, Op::Global { target, .. } | Op::Addr { target, .. }
            if ix.image.read_u32(target) == Some(VALUES[0].to_bits()))
         {
            continue;
         }
         let call = steps[at + 1..]
            .iter()
            .take(3)
            .find(|next| matches!(next.op, Op::Call(_)));
         if let Some(call) = call
            && super::rows::hookable(ix, call)
         {
            sites.push(call.at);
         }
      }
   }
   crate::only(sites, "account panel nameplate opacity")
}

/// How solid the member list's fade leaves the left of a picture, and the
/// widest a picture is read at: together they tell the row's plate from the
/// other functions naming `member-row`.
const FADE: f32 = 0.3;
const WIDEST: f32 = 1024.0;

/// The member list's own nameplate, which `Nameplate::render` has no part in:
/// `fn(self, pointed, id, window, cx, height, app) -> element`.
pub fn member_row(ix: &Index<'_>) -> Found<usize> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let mut starts = Vec::new();
   for at in ix.text(b"member-row") {
      for func in ix.loaders(at..at + 1).iter() {
         let loads = func.loads();
         if [FADE, WIDEST].iter().all(|value| {
            loads
               .iter()
               .any(|&load| ix.image.read_u32(load) == Some(value.to_bits()))
         }) {
            starts.push(func.start);
         }
      }
   }
   starts.sort_unstable();
   starts.dedup();
   crate::only(starts, "member row nameplate")
}

/// The call in [`member_row`] making the fade's first color,
/// `with_alpha(out, black, 0.3) -> out`.
pub fn member_fade(ix: &Index<'_>) -> Found<usize> {
   let func = ix
      .function(member_row(ix)?)
      .ok_or_else(|| "the member row has no start".to_owned())?;
   let steps = func.steps();
   let mut sites = Vec::new();
   for (at, step) in steps.iter().enumerate() {
      if !matches!(step.op, Op::Global { target, .. } | Op::Addr { target, .. }
         if ix.image.read_u32(target) == Some(FADE.to_bits()))
      {
         continue;
      }
      let call = steps[at + 1..]
         .iter()
         .take(3)
         .find(|next| matches!(next.op, Op::Call(_)));
      if let Some(call) = call
         && super::rows::hookable(ix, call)
      {
         sites.push(call.at);
      }
   }
   crate::only(sites, "member row fade")
}

/// How solid a member row's picture is while pointed at (0.6 at rest, loaded
/// just before).
const POINTED: f32 = 0.9;

/// The call in [`member_row`] dimming the picture,
/// `opacity(element, 0.6 or 0.9) -> element`.
pub fn member_opacity(ix: &Index<'_>) -> Found<usize> {
   let func = ix
      .function(member_row(ix)?)
      .ok_or_else(|| "the member row has no start".to_owned())?;
   let steps = func.steps();
   let mut sites = Vec::new();
   for (at, step) in steps.iter().enumerate() {
      if !matches!(step.op, Op::Global { target, .. } | Op::Addr { target, .. }
         if ix.image.read_u32(target) == Some(POINTED.to_bits()))
      {
         continue;
      }
      let call = steps[at + 1..]
         .iter()
         .take(8)
         .find(|next| matches!(next.op, Op::Call(_)));
      if let Some(call) = call
         && super::rows::hookable(ix, call)
      {
         sites.push(call.at);
      }
   }
   crate::only(sites, "member row opacity")
}

fn picks_opacity(ix: &Index<'_>, start: usize) -> bool {
   let Some(func) = ix.function(start) else {
      return false;
   };
   if func.start != start || !SIZE.contains(&func.size()) || !func.calls().is_empty() {
      return false;
   }
   let loads = func.loads();
   VALUES.iter().all(|value| {
      loads
         .iter()
         .any(|&at| ix.image.read_u32(at) == Some(value.to_bits()))
   })
}
