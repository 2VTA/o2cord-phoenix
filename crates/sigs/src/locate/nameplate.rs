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
