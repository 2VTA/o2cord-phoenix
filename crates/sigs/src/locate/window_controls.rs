//! o2cord: Discord's own minimize, maximize and close on Windows, to draw pictures in their place.
//!
//! `window_controls.rs` has one function drawing the three, and one drawing a button, which the
//! first calls once for each.

use crate::{
   Found,
   index::{
      Index,
      Isa,
   },
};

/// The least a button's function is long (1392 bytes on Windows x86-64).
const BUTTON: usize = 0x300;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct WindowControls {
   /// `controls(out, _, maximized, height, app) -> out`.
   pub row:    usize,
   /// `button(out: &mut Div, _, id, id_len, svg, svg_len, kind: u8) -> out`.
   pub button: usize,
}

pub fn window_controls(ix: &Index<'_>) -> Found<WindowControls> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let all = ix.source("window_controls.rs");
   let mut found = Vec::new();
   for button in all.iter().filter(|func| func.size() >= BUTTON) {
      let sites = ix.call_sites(button.start);
      for row in all.iter().filter(|func| func.start != button.start) {
         if sites.len() == 3 && sites.iter().all(|at| (row.start..row.end).contains(at)) {
            found.push((row.start, button.start));
         }
      }
   }
   let (row, button) = crate::only(found, "window buttons")?;
   Ok(WindowControls { row, button })
}
