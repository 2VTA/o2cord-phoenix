//! o2cord: a picture of the person's own on Discord's window and taskbar button. Only the running
//! window changes; the shortcut and the tray keep Discord's icon.
//!
//! The taskbar takes a button's picture from the shortcut of its app id, not from the window, so
//! the window is given an id of its own with an icon file, as o2cord's AppIcon does.

use std::{
   hash::{
      DefaultHasher,
      Hash as _,
      Hasher as _,
   },
   io::Cursor,
   path::PathBuf,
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
      Storage::EnhancedStorage::{
         PKEY_AppUserModel_ID,
         PKEY_AppUserModel_RelaunchCommand,
         PKEY_AppUserModel_RelaunchDisplayNameResource,
         PKEY_AppUserModel_RelaunchIconResource,
      },
      System::Com::{
         COINIT_APARTMENTTHREADED,
         CoInitializeEx,
         CoUninitialize,
         StructuredStorage::PROPVARIANT,
      },
      UI::Shell::PropertiesSystem::{
         IPropertyStore,
         SHGetPropertyStoreForWindow,
      },
      Foundation::{
         HWND,
         LPARAM,
         POINT,
         TRUE,
         WPARAM,
      },
      Graphics::Gdi::ScreenToClient,
      UI::WindowsAndMessaging::{
         CreateIconFromResourceEx,
         EnumWindows,
         GetCursorPos,
         GetWindowThreadProcessId,
         ICON_BIG,
         ICON_SMALL,
         IsWindowVisible,
         LR_DEFAULTCOLOR,
         PostMessageW,
         WM_MOUSEMOVE,
         WM_SETICON,
      },
   },
   core::BOOL,
};

use crate::own_pictures;

#[derive(Clone)]
struct Made {
   key:   String,
   big:   isize,
   small: isize,
   /// The icon file the taskbar reads, and the app id that goes with it: Windows reads the
   /// picture of an id once, so each picture has its own.
   file:  PathBuf,
   id:    String,
}

/// The picture and shape last made, so asking again only puts the same icons back.
static MADE: Mutex<Option<Made>> = Mutex::new(None);

/// The windows already given an id, and which.
static NAMED: Mutex<Vec<(isize, String)>> = Mutex::new(Vec::new());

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

fn png(source: &DynamicImage, size: u32, shape: &str) -> Option<Vec<u8>> {
   let mut png = Vec::new();
   shaped(source, size, shape)
      .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
      .ok()?;
   Some(png)
}

/// An `.ico` holding one 256 wide picture as it is, which Windows Vista and later read.
fn ico(png: &[u8]) -> Vec<u8> {
   // Header (reserved, type icon, one picture), then its entry (0 means 256 wide and high).
   let mut file = vec![0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 1, 0, 32, 0];
   file.extend_from_slice(&(png.len() as u32).to_le_bytes());
   file.extend_from_slice(&22u32.to_le_bytes());
   file.extend_from_slice(png);
   file
}

/// Writes the icon file beside the plugins, and removes the ones before it.
fn write_ico(png: &[u8], stamp: u64) -> Option<PathBuf> {
   let folder = phoenix_runtime::state()?.plugins_dir().parent()?.join("app-icon");
   std::fs::create_dir_all(&folder).ok()?;
   let file = folder.join(format!("{stamp:016x}.ico"));
   std::fs::write(&file, ico(png)).ok()?;
   for old in std::fs::read_dir(&folder).ok()?.flatten() {
      if old.path() != file {
         let _ = std::fs::remove_file(old.path());
      }
   }
   Some(file)
}

fn icon(source: &DynamicImage, size: u32, shape: &str) -> Option<isize> {
   let png = png(source, size, shape)?;
   let side = size as i32;
   // SAFETY: `png` is a whole PNG, which Windows reads as an icon's picture.
   let icon = unsafe {
      CreateIconFromResourceEx(&png, true, 0x0003_0000, side, side, LR_DEFAULTCOLOR)
   }
   .ok()?;
   Some(icon.0 as isize)
}

fn make(address: &str, shape: &str) -> Option<Made> {
   let key = format!("{shape} {address}");
   let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(last) = made.as_ref()
      && last.key == key
   {
      return Some(last.clone());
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
   let mut hasher = DefaultHasher::new();
   key.hash(&mut hasher);
   let stamp = hasher.finish();
   let new = Made {
      big: icon(&square, 256, shape)?,
      small: icon(&square, 32, shape)?,
      file: write_ico(&png(&square, 256, shape)?, stamp)?,
      id: format!("o2cord.AppIcon.Discord.{stamp:016x}"),
      key,
   };
   // The last icons stay: the windows may still be drawing them.
   *made = Some(new.clone());
   Some(new)
}

unsafe extern "system" fn list(window: HWND, found: LPARAM) -> BOOL {
   let mut process = 0;
   // SAFETY: `window` is the one Windows is listing, and `found` is the list `windows` holds
   // for as long as the listing runs.
   unsafe {
      GetWindowThreadProcessId(window, Some(&raw mut process));
      if process == std::process::id() && IsWindowVisible(window).as_bool() {
         (*(found.0 as *mut Vec<isize>)).push(window.0 as isize);
      }
   }
   TRUE
}

/// Discord's windows that are on screen.
fn windows_now() -> Vec<isize> {
   let mut found: Vec<isize> = Vec::new();
   // SAFETY: the listing ends before `found` does.
   let _ = unsafe { EnumWindows(Some(list), LPARAM((&raw mut found) as isize)) };
   found
}

/// Tells Discord's windows the pointer moved to where it already is, so they handle an input.
pub fn nudge() {
   for window in windows_now() {
      let window = HWND(window as *mut _);
      let mut at = POINT::default();
      // SAFETY: `at` is this call's own, and the message is posted, not waited on.
      unsafe {
         if GetCursorPos(&raw mut at).is_ok() && ScreenToClient(window, &raw mut at).as_bool() {
            let place = (at.x as u16 as isize) | ((at.y as u16 as isize) << 16);
            let _ = PostMessageW(Some(window), WM_MOUSEMOVE, WPARAM(0), LPARAM(place));
         }
      }
   }
}

/// Gives `window` the app id and icon file of `made`, or takes them back off. The values go
/// before the id: Windows reads them when the id arrives.
fn name(window: isize, made: Option<&Made>, relaunch: &str) -> windows::core::Result<()> {
   // SAFETY: a window of this process; the store is released before the thread's COM is.
   unsafe {
      let store: IPropertyStore = SHGetPropertyStoreForWindow(HWND(window as *mut _))?;
      let value = |text: Option<String>| text.map_or_else(PROPVARIANT::default, |text| PROPVARIANT::from(text.as_str()));
      store.SetValue(&PKEY_AppUserModel_RelaunchCommand, &value(made.map(|_| relaunch.to_owned())))?;
      store.SetValue(&PKEY_AppUserModel_RelaunchDisplayNameResource, &value(made.map(|_| "Discord".to_owned())))?;
      store.SetValue(&PKEY_AppUserModel_RelaunchIconResource, &value(made.map(|made| format!("{},0", made.file.display()))))?;
      store.SetValue(&PKEY_AppUserModel_ID, &value(made.map(|made| made.id.clone())))
   }
}

/// The taskbar's half of [`apply`], on a thread of its own: the shell may wait on the window's
/// thread, which the plugin asking must not.
fn taskbar(made: Option<Made>, windows: Vec<isize>) {
   let relaunch = crate::o2update::relaunch_command();
   std::thread::spawn(move || {
      let mut named = NAMED.lock().unwrap_or_else(PoisonError::into_inner);
      // SAFETY: paired with the uninitialize below.
      let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
      for window in windows {
         let id = made.as_ref().map(|made| made.id.clone());
         let have = named.iter().find(|(held, _)| *held == window).map(|(_, id)| id.clone());
         if have == id {
            continue;
         }
         match name(window, made.as_ref(), &relaunch) {
            Ok(()) => {
               named.retain(|(held, _)| *held != window);
               if let Some(id) = id {
                  named.push((window, id));
               }
            },
            Err(err) => log::warn!("o2appicon: {err}"),
         }
      }
      if com.is_ok() {
         // SAFETY: this thread's initialize succeeded.
         unsafe { CoUninitialize() };
      }
   });
}

/// Puts the picture at `address` on Discord's windows, or gives them their own icon back when
/// there is none.
pub fn apply(address: Option<&str>, shape: &str) -> bool {
   let made = match address {
      Some(address) => match make(address, shape) {
         Some(made) => Some(made),
         None => return false,
      },
      None => None,
   };
   let (big, small) = made.as_ref().map_or((0, 0), |made| (made.big, made.small));
   let windows = windows_now();
   for &window in &windows {
      for (kind, icon) in [(ICON_BIG, big), (ICON_SMALL, small)] {
         // SAFETY: posted, so no window's thread is waited on; the icons stay made.
         let _ = unsafe {
            PostMessageW(Some(HWND(window as *mut _)), WM_SETICON, WPARAM(kind as usize), LPARAM(icon))
         };
      }
   }
   taskbar(made, windows);
   true
}
