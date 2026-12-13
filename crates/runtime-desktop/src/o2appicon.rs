//! o2cord: a picture of the person's own on Discord's window and taskbar button. Only the running
//! window changes; the shortcut and the tray keep Discord's icon.

use std::{
   io::Cursor,
   sync::{
      Mutex,
      PoisonError,
   },
};

use image::{
   DynamicImage,
   ImageFormat,
   RgbaImage,
   imageops::FilterType,
};
use windows::{
   Win32::{
      Foundation::{
         HWND,
         LPARAM,
         TRUE,
         WPARAM,
      },
      UI::WindowsAndMessaging::{
         CreateIconFromResourceEx,
         EnumWindows,
         GetWindowThreadProcessId,
         ICON_BIG,
         ICON_SMALL,
         IsWindowVisible,
         LR_DEFAULTCOLOR,
         PostMessageW,
         WM_SETICON,
      },
   },
   core::BOOL,
};

use crate::own_pictures;

/// The picture and shape last made, so asking again only puts the same icons back.
static MADE: Mutex<Option<(String, isize, isize)>> = Mutex::new(None);

/// How much of a `size` wide square the shape keeps at `(x, y)`, for a smooth edge.
fn coverage(x: u32, y: u32, size: u32, radius: f32) -> f32 {
   let half = size as f32 / 2.0;
   let inner = half - radius;
   let dx = ((x as f32 + 0.5 - half).abs() - inner).max(0.0);
   let dy = ((y as f32 + 0.5 - half).abs() - inner).max(0.0);
   (radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0)
}

fn shaped(source: &DynamicImage, size: u32, shape: &str) -> RgbaImage {
   let mut out = source.resize_exact(size, size, FilterType::Lanczos3).to_rgba8();
   let radius = match shape {
      "circle" => size as f32 / 2.0,
      "rounded" => size as f32 * 0.22,
      _ => return out,
   };
   for (x, y, pixel) in out.enumerate_pixels_mut() {
      pixel.0[3] = (f32::from(pixel.0[3]) * coverage(x, y, size, radius)) as u8;
   }
   out
}

fn icon(source: &DynamicImage, size: u32, shape: &str) -> Option<isize> {
   let mut png = Vec::new();
   shaped(source, size, shape)
      .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
      .ok()?;
   let side = size as i32;
   // SAFETY: `png` is a whole PNG, which Windows reads as an icon's picture.
   let icon = unsafe {
      CreateIconFromResourceEx(&png, true, 0x0003_0000, side, side, LR_DEFAULTCOLOR)
   }
   .ok()?;
   Some(icon.0 as isize)
}

fn make(address: &str, shape: &str) -> Option<(isize, isize)> {
   let key = format!("{shape} {address}");
   let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some((last, big, small)) = made.as_ref()
      && *last == key
   {
      return Some((*big, *small));
   }
   let bytes = own_pictures::asset(&own_pictures::drawn(address))?;
   let picture = image::load_from_memory(&bytes).ok()?;
   let side = picture.width().min(picture.height());
   let square = picture.crop_imm(
      (picture.width() - side) / 2,
      (picture.height() - side) / 2,
      side,
      side,
   );
   let icons = (icon(&square, 256, shape)?, icon(&square, 32, shape)?);
   // The last icons stay: the windows may still be drawing them.
   *made = Some((key, icons.0, icons.1));
   Some(icons)
}

unsafe extern "system" fn set(window: HWND, icons: LPARAM) -> BOOL {
   let mut process = 0;
   // SAFETY: `window` is the one Windows is listing, and `icons` is the pair `apply` holds
   // for as long as the listing runs. Posted, so no window's thread is waited on.
   unsafe {
      GetWindowThreadProcessId(window, Some(&raw mut process));
      if process == std::process::id() && IsWindowVisible(window).as_bool() {
         let (big, small) = *(icons.0 as *const (isize, isize));
         for (kind, icon) in [(ICON_BIG, big), (ICON_SMALL, small)] {
            let _ = PostMessageW(Some(window), WM_SETICON, WPARAM(kind as usize), LPARAM(icon));
         }
      }
   }
   TRUE
}

/// Puts the picture at `address` on Discord's windows, or gives them their own icon back when
/// there is none.
pub fn apply(address: Option<&str>, shape: &str) -> bool {
   let icons = match address {
      Some(address) => match make(address, shape) {
         Some(icons) => icons,
         None => return false,
      },
      None => (0, 0),
   };
   // SAFETY: the listing ends before `icons` does.
   unsafe { EnumWindows(Some(set), LPARAM((&raw const icons) as isize)) }.is_ok()
}
