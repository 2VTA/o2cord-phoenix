//! o2cord: locates the render of `Workspace`, everything in Discord's window,
//! for a picture behind it.

use phoenix_hook::pattern::Pattern;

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

/// Where `Interactivity`, of `size` bytes, keeps what its box does to the mouse
/// over what is behind it: 0 nothing, 1 blocks it (`occlude`), 2 all but
/// scrolling.
///
/// It is the only one of its last bytes that a setter makes 1 and another 2,
/// both right after the call that hands them the `Interactivity`.
pub fn mouse_blocking(ix: &Index<'_>, size: usize) -> Found<usize> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let setters = |pattern| {
      ix.image
         .scan(pattern)
         .into_iter()
         .filter_map(|at| {
            let code = ix.image.segments.iter().find(|part| part.contains(at))?;
            let code = code.bytes.get(at - code.addr..)?;
            let word = |from: usize| Some(i32::from_le_bytes(code.get(from..from + 4)?.try_into().ok()?));
            let getter = (at + 5).checked_add_signed(isize::try_from(word(1)?).ok()?)?;
            let field = usize::try_from(word(8)?).ok()?;
            (size.saturating_sub(16)..size)
               .contains(&field)
               .then_some((getter, field))
         })
         .collect::<Vec<_>>()
   };
   let all = setters(Pattern::new("E8 ?? ?? ?? ?? 90 C6 80 ?? ?? 00 00 01"));
   let both = setters(Pattern::new("E8 ?? ?? ?? ?? 90 C6 80 ?? ?? 00 00 02"))
      .into_iter()
      .filter(|setter| all.contains(setter))
      .map(|(_, field)| field)
      .collect();
   crate::only(both, "what a box does to the mouse behind it")
}
