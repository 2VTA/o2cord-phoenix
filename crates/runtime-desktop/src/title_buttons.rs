//! o2cord: plugins' buttons in the bar at the top of the window, left of
//! Discord's own Inbox, for `phoenix.ui.addTitleButton`.
//!
//! The bar adds Inbox to its row with one `when(row, shown, ...)`, which takes
//! the row and gives it back. [`detour`] puts the buttons into that row first.

use std::{
   panic::{
      self,
      AssertUnwindSafe,
   },
   ptr,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::workspace;

use crate::gpui::RawDiv;

/// `when(out: &mut Div, row: &mut Div, captures) -> out`.
type InboxFn = unsafe extern "C" fn(*mut u8, *mut u8, usize) -> *mut u8;

static ORIGINAL: OnceLock<InboxFn> = OnceLock::new();
/// See [`workspace::mouse_blocking`].
static BLOCKING: OnceLock<usize> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let blocking = crate::located::get("workspace::mouse_blocking", || {
      let layout = crate::gpui::layout().ok_or("no layout of a box")?;
      workspace::mouse_blocking(ix, layout.div.interactivity_size)
   });
   match blocking {
      Ok(field) => {
         let _ = BLOCKING.set(field);
      },
      Err(err) => {
         log::warn!("title buttons: {err}, none are drawn");
         return;
      },
   }
   let hooked =
      crate::located::get("workspace::inbox", || workspace::inbox(ix)).and_then(|inbox| {
         // SAFETY: `inbox` is the bar's `when`, whose arguments the detour
         // forwards unchanged.
         let original = unsafe { image.hook_entry(inbox, detour as *const () as usize) }
            .map_err(|err| err.to_string())?;
         // SAFETY: the trampoline keeps its signature.
         let _ = ORIGINAL.set(unsafe { std::mem::transmute::<usize, InboxFn>(original) });
         Ok(inbox)
      });
   match hooked {
      Ok(inbox) => log::info!("title buttons: hooked the bar @ {inbox:#x}"),
      Err(err) => log::warn!("title buttons: {err}, none are drawn"),
   }
}

/// Keeps the mouse over `div` from what is behind it. The bar is what Windows
/// moves the window by, which would take every press from a button on it.
pub fn block_mouse(div: &mut RawDiv) {
   if let (Some(&field), Some(interactivity)) = (BLOCKING.get(), crate::modal::interactivity(div)) {
      // SAFETY: the box's live `Interactivity`, which has this byte.
      unsafe { interactivity.add(field).write(1) };
   }
}

pub fn ready() -> bool {
   ORIGINAL.get().is_some()
}

unsafe extern "C" fn detour(out: *mut u8, row: *mut u8, captures: usize) -> *mut u8 {
   if !row.is_null() {
      let _ = panic::catch_unwind(AssertUnwindSafe(|| {
         let size = crate::gpui::layout().map_or(0, |layout| layout.div.size);
         if size == 0 || size > size_of::<RawDiv>() {
            return;
         }
         let mut div = RawDiv::zeroed();
         // SAFETY: `row` is the bar's live `Div` of `size` bytes, which moves
         // out and back. It need not be aligned like ours.
         unsafe {
            ptr::copy_nonoverlapping(row, div.as_mut_ptr(), size);
            crate::composer::buttons::join_title(&mut div);
            ptr::copy_nonoverlapping(div.as_mut_ptr(), row, size);
         }
      }));
   }
   let original = ORIGINAL.get().expect("set before the hook runs");
   // SAFETY: the original's own arguments.
   unsafe { original(out, row, captures) }
}
