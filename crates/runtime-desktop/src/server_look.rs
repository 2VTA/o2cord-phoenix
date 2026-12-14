//! o2cord: a picture behind all of Discord while a chosen server is open.
//!
//! The finished workspace goes into a box of ours that has the picture first,
//! and Discord's large surfaces turn see-through for as long
//! ([`tints`], which `mana_theme` lays over the colors it installs). The
//! pictures are files named for their server in o2cord's `server-pictures`
//! folder, and whatever address a plugin gave a server without one.

use std::{
   collections::HashMap,
   fs,
   panic::{
      self,
      AssertUnwindSafe,
   },
   path::PathBuf,
   ptr,
   sync::{
      LazyLock,
      OnceLock,
      PoisonError,
      RwLock,
      atomic::{
         AtomicBool,
         AtomicU32,
         Ordering,
      },
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::pictures;
use phoenix_sigs::locate::workspace;

use crate::gpui::{
   self,
   RawAnyElement,
};

/// `Workspace::render(out, self, parts, window, cx) -> out`, with an
/// `AnyElement` for `out`.
type RenderFn =
   unsafe extern "C" fn(*mut RawAnyElement, usize, usize, usize, usize) -> *mut RawAnyElement;

static ORIGINAL: OnceLock<RenderFn> = OnceLock::new();

/// Asset paths of pictures from this PC start with this, then the server and
/// when its file was written.
const PREFIX: &str = "o2cord/server-pictures/";
const KINDS: [&str; 5] = ["jpg", "png", "gif", "webp", "jpeg"];
/// The largest picture read from this PC.
pub const LARGEST: u64 = 25 * 1024 * 1024;

/// How see-through each surface gets at a strength of 1, where 0 is not at all.
/// What is drawn over the window, like menus and modals, keeps its color.
const SURFACES: [(&str, f32); 7] = [
   ("app-frame-background", 1.0),
   ("background-base-lowest", 0.55),
   ("background-base-lower", 0.5),
   ("background-base-low", 0.65),
   ("chat-background", 0.65),
   ("chat-background-default", 0.65),
   ("home-background", 0.65),
];
/// What lies under the picture while it loads, and the dark over it, so light
/// pictures leave the text readable.
const UNDER: [f32; 4] = [0.65, 0.5, 0.04, 1.0];
const DARK: [f32; 4] = [0.0, 0.0, 0.0, 0.12];

/// A plugin turned it on.
static ON: AtomicBool = AtomicBool::new(false);
/// How much of the picture shows, 0 to 1, as an `f32`'s bits.
static STRENGTH: AtomicU32 = AtomicU32::new(0);

/// Picture addresses by server, from a plugin.
static GIVEN: LazyLock<RwLock<HashMap<u64, String>>> = LazyLock::new(RwLock::default);
/// What is drawn behind the open server, looked up when that changes and not in
/// every frame.
static SHOWN: RwLock<Option<String>> = RwLock::new(None);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let located = crate::located::get("workspace::render", || workspace::render(ix));
   let hooked = located.and_then(|render| {
      // SAFETY: `render` is `Workspace::render`, whose arguments the detour
      // forwards unchanged.
      let original = unsafe { image.hook_entry(render, detour as *const () as usize) }
         .map_err(|err| err.to_string())?;
      // SAFETY: the trampoline keeps the render's signature.
      let _ = ORIGINAL.set(unsafe { std::mem::transmute::<usize, RenderFn>(original) });
      Ok(render)
   });
   match hooked {
      Ok(render) => log::info!("server look: hooked the workspace @ {render:#x}"),
      Err(err) => log::warn!("server look: {err}, servers keep Discord's look"),
   }
}

/// Whether the workspace is hooked, so something can be drawn over it.
pub fn hooked() -> bool {
   ORIGINAL.get().is_some()
}

/// Turns the pictures on, showing `strength` of them, or off with `None`.
pub fn set(strength: Option<f32>) {
   ON.store(strength.is_some(), Ordering::Relaxed);
   if let Some(strength) = strength {
      STRENGTH.store(strength.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
   }
   changed();
}

/// Gives `server` the picture at `url`, for when this PC has none for it.
pub fn give(server: u64, url: Option<String>) {
   let mut given = GIVEN.write().unwrap_or_else(PoisonError::into_inner);
   match url {
      Some(url) => given.insert(server, url),
      None => given.remove(&server),
   };
   drop(given);
   changed();
}

/// Looks the open server's picture up again and redraws when it is another one.
pub fn changed() {
   let server = pictures::server();
   let next = (ON.load(Ordering::Relaxed) && server != 0 && ORIGINAL.get().is_some())
      .then(|| own(server).or_else(|| given(server)))
      .flatten();
   let mut shown = SHOWN.write().unwrap_or_else(PoisonError::into_inner);
   if next.is_none() && shown.is_none() {
      return;
   }
   log::info!(
      "server look: {}",
      next.as_deref().unwrap_or("back to Discord's")
   );
   *shown = next;
   drop(shown);
   crate::mana_theme::tint_changed();
}

fn given(server: u64) -> Option<String> {
   GIVEN
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .get(&server)
      .cloned()
}

/// Where the pictures from this PC are.
pub fn folder() -> Option<PathBuf> {
   phoenix_runtime::state().map(|state| state.plugins_dir().with_file_name("server-pictures"))
}

fn file_of(server: u64) -> Option<PathBuf> {
   let folder = folder()?;
   KINDS
      .iter()
      .map(|kind| folder.join(format!("{server}.{kind}")))
      .find(|file| fs::metadata(file).is_ok_and(|file| file.is_file() && file.len() <= LARGEST))
}

/// The asset path of `server`'s picture from this PC. A picture put in its
/// place gets another path, so GPUI does not keep showing the old one.
fn own(server: u64) -> Option<String> {
   let file = file_of(server)?;
   let written = fs::metadata(&file)
      .ok()?
      .modified()
      .ok()?
      .duration_since(std::time::UNIX_EPOCH)
      .ok()?
      .as_secs();
   let kind = file.extension()?.to_str()?;
   Some(format!("{PREFIX}{server}/{written}.{kind}"))
}

/// The file behind an asset path from [`own`].
pub fn asset(path: &str) -> Option<Vec<u8>> {
   let server = path.strip_prefix(PREFIX)?.split('/').next()?.parse().ok()?;
   fs::read(file_of(server)?).ok()
}

/// Puts `from` in as `server`'s picture, or takes its picture away with `None`.
pub fn keep(server: u64, from: Option<&std::path::Path>) -> Result<(), String> {
   let folder = folder().ok_or("o2cord has not started")?;
   let kind = match from {
      None => None,
      Some(from) => {
         let kind = from
            .extension()
            .and_then(|kind| kind.to_str())
            .map(str::to_ascii_lowercase)
            .filter(|kind| KINDS.contains(&kind.as_str()))
            .ok_or("that file is not a picture")?;
         if fs::metadata(from).map_err(|err| err.to_string())?.len() > LARGEST {
            return Err("that picture is over 25 MB".to_owned());
         }
         Some(kind)
      },
   };
   fs::create_dir_all(&folder).map_err(|err| err.to_string())?;
   // Read first: the one picked can be the one that is replaced.
   let bytes = from
      .map(fs::read)
      .transpose()
      .map_err(|err| err.to_string())?;
   while let Some(old) = file_of(server) {
      fs::remove_file(old).map_err(|err| err.to_string())?;
   }
   if let (Some(bytes), Some(kind)) = (bytes, kind) {
      fs::write(folder.join(format!("{server}.{kind}")), bytes).map_err(|err| err.to_string())?;
   }
   changed();
   Ok(())
}

/// Says what came of a button of the plugin's, in a banner.
fn say(title: &str, body: Option<String>) {
   let _ = crate::notices::show(crate::notices::Notice {
      source: "o2cord".to_owned(),
      title: title.to_owned(),
      body,
      accent: None,
      duration: Some(std::time::Duration::from_secs(5)),
      pressable: false,
      picture: None,
      actions: Vec::new(),
   });
}

/// Takes away the picture `server`, or the open one, has from this PC.
pub fn forget(server: Option<u64>) {
   match server.unwrap_or_else(pictures::server) {
      0 => say("Open a server first", None),
      server => match keep(server, None) {
         Ok(()) => say("This server's picture is gone", None),
         Err(err) => say("The picture stays", Some(err)),
      },
   }
}

/// Asks for a picture on this PC for `server`, or the open one, in Windows' own window,
/// which runs on a thread of its own.
#[cfg(windows)]
pub fn choose(server: Option<u64>) {
   static ASKING: AtomicBool = AtomicBool::new(false);
   let server = server.unwrap_or_else(pictures::server);
   if server == 0 {
      return say("Open a server first", None);
   }
   if ASKING.swap(true, Ordering::AcqRel) {
      return;
   }
   std::thread::spawn(move || {
      if let Some(file) = ask("Picture for this server") {
         match keep(server, Some(&file)) {
            Ok(()) => say("This server has its picture", None),
            Err(err) => say("That picture can't be used", Some(err)),
         }
      }
      ASKING.store(false, Ordering::Release);
   });
}

#[cfg(windows)]
pub fn ask(title: &str) -> Option<PathBuf> {
   ask_for(title, "Pictures\0*.jpg;*.jpeg;*.png;*.gif;*.webp\0\0")
}

/// [`ask`] for the kinds in `filter`, as Windows lists them.
#[cfg(windows)]
pub fn ask_for(title: &str, filter: &str) -> Option<PathBuf> {
   use std::os::windows::ffi::OsStringExt as _;

   use windows::{
      Win32::UI::{
         Controls::Dialogs::{
            GetOpenFileNameW,
            OFN_EXPLORER,
            OFN_FILEMUSTEXIST,
            OFN_NOCHANGEDIR,
            OPENFILENAMEW,
         },
         WindowsAndMessaging::GetForegroundWindow,
      },
      core::{
         PCWSTR,
         PWSTR,
      },
   };

   let kinds = filter
      .encode_utf16()
      .collect::<Vec<_>>();
   let title = title.encode_utf16().chain([0]).collect::<Vec<_>>();
   let mut file = vec![0u16; 1024];
   let mut asked = OPENFILENAMEW {
      lStructSize: u32::try_from(size_of::<OPENFILENAMEW>()).ok()?,
      // SAFETY: takes nothing.
      hwndOwner: unsafe { GetForegroundWindow() },
      lpstrFilter: PCWSTR(kinds.as_ptr()),
      lpstrTitle: PCWSTR(title.as_ptr()),
      lpstrFile: PWSTR(file.as_mut_ptr()),
      nMaxFile: u32::try_from(file.len()).ok()?,
      Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR,
      ..Default::default()
   };
   // SAFETY: every pointer in it outlives the call.
   if !unsafe { GetOpenFileNameW(&raw mut asked) }.as_bool() {
      return None;
   }
   let end = file.iter().position(|&unit| unit == 0)?;
   Some(std::ffi::OsString::from_wide(&file[..end]).into())
}

/// Asks where to save a file that is called `name` unless told otherwise.
#[cfg(windows)]
pub fn ask_where(name: &str) -> Option<PathBuf> {
   use std::os::windows::ffi::OsStringExt as _;

   use windows::{
      Win32::UI::{
         Controls::Dialogs::{
            GetSaveFileNameW,
            OFN_EXPLORER,
            OFN_NOCHANGEDIR,
            OFN_OVERWRITEPROMPT,
            OFN_PATHMUSTEXIST,
            OPENFILENAMEW,
         },
         WindowsAndMessaging::GetForegroundWindow,
      },
      core::{
         PCWSTR,
         PWSTR,
      },
   };

   // What Windows takes in no file name.
   let name = name
      .chars()
      .map(|letter| if letter.is_control() || r#"\/:*?"<>|"#.contains(letter) { '_' } else { letter })
      .take(120)
      .collect::<String>();
   let kind = name.rsplit_once('.').map_or("", |(_, kind)| kind);
   let sort = if kind == "json" { "file" } else { "picture" };
   let filter = format!("{} {sort}\0*.{kind}\0All files\0*.*\0\0", kind.to_uppercase())
      .encode_utf16()
      .collect::<Vec<_>>();
   let extension = kind.encode_utf16().chain([0]).collect::<Vec<_>>();
   let mut file = name.encode_utf16().collect::<Vec<_>>();
   file.resize(1024, 0);
   let mut asked = OPENFILENAMEW {
      lStructSize: u32::try_from(size_of::<OPENFILENAMEW>()).ok()?,
      // SAFETY: takes nothing.
      hwndOwner: unsafe { GetForegroundWindow() },
      lpstrFilter: PCWSTR(filter.as_ptr()),
      lpstrFile: PWSTR(file.as_mut_ptr()),
      nMaxFile: u32::try_from(file.len()).ok()?,
      lpstrDefExt: PCWSTR(extension.as_ptr()),
      Flags: OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
      ..Default::default()
   };
   // SAFETY: every pointer in it outlives the call.
   if !unsafe { GetSaveFileNameW(&raw mut asked) }.as_bool() {
      return None;
   }
   let end = file.iter().position(|&unit| unit == 0)?;
   Some(std::ffi::OsString::from_wide(&file[..end]).into())
}

/// The surfaces to see through and how opaque each stays, 0 to 1, while there is
/// a picture.
pub fn tints() -> Option<impl Iterator<Item = (&'static str, f32)>> {
   let server = SHOWN
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .is_some();
   let strength = f32::from_bits(STRENGTH.load(Ordering::Relaxed));
   // Over the theme's picture every panel stays as solid as its setting says.
   let ink = if server { None } else { crate::o2ink::tints() };
   let tape = if server { None } else { crate::o2crt::tape().map(|tape| tape.solid) };
   (server || tape.is_some() || ink.is_some()).then(|| {
      SURFACES.iter().map(move |&(name, clear)| {
         if let Some(&(_, opaque)) = ink.iter().flatten().find(|(inked, _)| *inked == name) {
            return (name, opaque);
         }
         let opaque = match tape {
            Some(_) if name == "app-frame-background" => 0.0,
            Some(solid) => solid,
            None => 1.0 - clear * strength,
         };
         (name, opaque)
      })
   })
}

unsafe extern "C" fn detour(
   out: *mut RawAnyElement,
   this: usize,
   parts: usize,
   window: usize,
   cx: usize,
) -> *mut RawAnyElement {
   let original = ORIGINAL.get().expect("set before the hook runs");
   // SAFETY: the original's own arguments.
   let ret = unsafe { original(out, this, parts, window, cx) };
   let shown = SHOWN
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .clone();
   let crt = panic::catch_unwind(crate::o2crt::wanted).unwrap_or(false);
   let tape = crate::o2crt::tape();
   let _ = panic::catch_unwind(|| {
      crate::o2ink::follow();
      crate::o2lean::follow();
   });
   let ink = crate::o2ink::look().is_some();
   let tray = crate::composer::buttons::tray_open();
   if (shown.is_some() || crt || ink || tray)
      && !out.is_null()
      && cx != 0
   {
      let _ = panic::catch_unwind(AssertUnwindSafe(|| {
         // SAFETY: `cx` is the render's `Context<Workspace>`, whose first word
         // is the `App`.
         let app = unsafe { ptr::with_exposed_provenance::<usize>(cx).read() };
         gpui::with_app(ptr::with_exposed_provenance_mut(app), || {
            // SAFETY: the original wrote its element to `out`.
            unsafe {
               // A server's picture goes before the theme's.
               if let Some(picture) = &shown {
                  let _ = behind(out, picture, DARK);
               } else if let Some(tape) = &tape {
                  let _ = behind(out, &tape.url, [0.0, 0.0, 0.0, tape.dim]);
               } else if ink {
                  let _ = crate::o2ink::behind(out);
               }
               // Under the screen effects, as in o2cord.
               if tray {
                  let _ = crate::composer::buttons::tray_over(out);
               }
               if crt {
                  let _ = crate::o2crt::over(out);
               }
            }
         });
      }));
   }
   ret
}

/// Puts the element at `out` into a box with `picture` behind it.
///
/// # Safety
///
/// `out` holds a live `AnyElement`.
unsafe fn behind(out: *mut RawAnyElement, picture: &str, dim: [f32; 4]) -> Option<()> {
   let backdrop = gpui::Backdrop {
      shape: None,
      zoom:  1.0,
      at:    [50.0; 2],
      place: gpui::Place::Cover,
   };
   // The server list keeps its look: the picture starts beside it.
   let rail = crate::sidebar::rail_width();
   let mut scene = gpui::layer(rail, Some(UNDER))?;
   let mut image = gpui::backdrop_any(picture, &backdrop)?;
   let mut dark = gpui::div_any(gpui::layer(0.0, Some(dim))?)?;
   gpui::push_any(&mut scene, &mut image);
   gpui::push_any(&mut scene, &mut dark);
   let mut scene = gpui::div_any(scene)?;
   let list = crate::mana_theme::own_token("background-base-lowest")
      .map(|color| crate::mana_theme::color_to_hsla(color, None));
   let mut list = gpui::div_any(gpui::layer(0.0, list)?)?;
   let mut whole = gpui::whole()?;
   gpui::push_any(&mut whole, &mut list);
   gpui::push_any(&mut whole, &mut scene);
   // SAFETY: the caller's element, which moves into the box or goes back.
   let mut view = unsafe { ptr::read(out) };
   if !gpui::push_any(&mut whole, &mut view) {
      // SAFETY: it was not moved.
      unsafe { ptr::write(out, view) };
      return None;
   }
   gpui::write_any(whole, out);
   Some(())
}
