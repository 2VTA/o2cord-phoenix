//! o2cord: locates the render of `Workspace`, everything in Discord's window,
//! for a picture behind it.

use crate::{
   Found,
   index::{
      Index,
      Isa,
   },
};

/// Ids the render gives the boxes it builds.
const IDS: [&[u8]; 3] = [b"app-title", b"app-body", b"app-right-side-panel"];

/// `Workspace::render`, `fn(out: *mut AnyElement, self, parts, window, cx)`.
pub fn render(ix: &Index<'_>) -> Found<usize> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let [title, body, side] = IDS.map(|id| {
      ix.literal(id)
         .iter()
         .map(|func| func.start)
         .collect::<Vec<_>>()
   });
   let render = title
      .into_iter()
      .filter(|start| body.contains(start) && side.contains(start))
      .collect();
   crate::only(render, "Workspace::render")
}

/// `when(out: *mut Div, row: *mut Div, captures)`, which adds Inbox to the bar
/// at the top of the window.
pub fn inbox(ix: &Index<'_>) -> Found<usize> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let target = ix
      .literal(b"inbox-target")
      .iter()
      .map(|func| func.start)
      .collect::<Vec<_>>();
   let inbox = ix
      .literal(b"title-bar-inbox")
      .iter()
      .map(|func| func.start)
      .filter(|start| target.contains(start))
      .collect();
   crate::only(inbox, "the window bar's Inbox")
}
