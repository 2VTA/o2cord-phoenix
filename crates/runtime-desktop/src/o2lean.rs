//! o2cord: less memory. What Discord and the graphics driver let go of but
//! still hold goes back to Windows now and then, for everybody. With the Low
//! Memory theme that happens more often, and pictures are asked for smaller and
//! standing still, as a moving one is kept as every picture it is made of.

use std::{
   sync::{
      Once,
      atomic::{
         AtomicBool,
         AtomicU32,
         Ordering,
      },
   },
   time::Duration,
};

use crate::mana_theme;

const FILE: &str = "o2cord-lite.theme.css";

static ON: AtomicBool = AtomicBool::new(false);
static STILL: AtomicBool = AtomicBool::new(false);
/// The largest a face and a picture in a message may be, in pixels.
static FACE: AtomicU32 = AtomicU32::new(0);
static PICTURE: AtomicU32 = AtomicU32::new(0);
/// Pictures people send that move, which are the largest of all.
static GIFS: AtomicBool = AtomicBool::new(false);
/// The graphics driver's spare memory goes back on the next render, as Discord
/// draws on that thread.
static TRIM: AtomicBool = AtomicBool::new(false);

/// What a plugin takes, as its card says it: whether it can take much more than
/// its own part, and the sentence. Plugins that are off have what they took
/// when they were last measured (build 8).
pub fn plugin_note(name: &str) -> Option<(bool, String)> {
   const MEASURED: [(&str, u32, &str); 25] = [
      ("anti-move", 52, ""),
      ("app-icon", 28, ""),
      ("avatar-request", 66, ""),
      ("badges", 67, "the pictures of the badges"),
      ("banners", 45, "the banners it shows"),
      ("boosted-servers", 47, ""),
      ("callie-requests", 111, ""),
      ("custom-profile", 656, "the pictures you pick"),
      ("fake-playing", 36, ""),
      ("gif-collections", 60, "the GIFs while its window is open"),
      ("message-logger", 44, "the messages it keeps"),
      ("nameplates", 61, "the moving pictures behind names"),
      ("plugin-share", 57, ""),
      ("presence", 99, ""),
      ("profiles", 56, "the moving pictures behind profiles"),
      ("review", 64, ""),
      ("role-color", 28, ""),
      ("server-look", 26, "the picture behind the server"),
      ("settings", 16, ""),
      ("typing", 83, ""),
      ("view-icons", 47, "the picture while it is open"),
      ("voice", 41, "a little while you are in a call"),
      ("whats-new", 28, ""),
      ("widget", 41, ""),
      ("window-controls", 26, "its three pictures"),
   ];
   let known = MEASURED.iter().find(|(known, ..)| name.strip_prefix("o2cord-") == Some(*known));
   let more = known.map_or("", |&(.., more)| more);
   let kb = phoenix_runtime::js::plugin_memory(name).or(known.map(|&(_, measured, _)| measured))?;
   let part = f64::from(kb) / 1024.0 / f64::from(os::used_mb().max(1)) * 100.0;
   let more = if more.is_empty() { String::new() } else { format!(" + {more}") };
   let part = if part < 0.01 { "under 0.01".to_owned() } else { format!("{part:.2}") };
   Some((!more.is_empty(), format!("Memory: {kb} KB ({part}% of Discord){more}")))
}

/// Looks at what is picked. Called on every render of the workspace.
pub fn follow() {
   static TIDIER: Once = Once::new();
   TIDIER.call_once(|| {
      let _ = std::thread::Builder::new().name("o2cord-tidy".to_owned()).spawn(tidy);
   });
   if TRIM.swap(false, Ordering::Relaxed) {
      os::trim();
   }
   let on = mana_theme::active_file().as_deref() == Some(FILE);
   ON.store(on, Ordering::Relaxed);
   if !on {
      return;
   }
   let picked = mana_theme::theme_settings(FILE);
   let switch = |name: &str| picked.get(name).and_then(serde_json::Value::as_bool).unwrap_or(true);
   let (face, picture) = match picked.get("pictures").and_then(serde_json::Value::as_str) {
      Some("Small") => (64, 400),
      Some("Discord_sizes") => (0, 0),
      _ => (48, 280),
   };
   FACE.store(face, Ordering::Relaxed);
   PICTURE.store(picture, Ordering::Relaxed);
   STILL.store(switch("still"), Ordering::Relaxed);
   GIFS.store(switch("gifs"), Ordering::Relaxed);
}

/// A smaller address for the picture at `url`, when it can be had smaller.
pub fn smaller(url: &str) -> Option<String> {
   if !ON.load(Ordering::Relaxed) {
      return None;
   }
   lighter(
      url,
      FACE.load(Ordering::Relaxed),
      PICTURE.load(Ordering::Relaxed),
      STILL.load(Ordering::Relaxed),
      GIFS.load(Ordering::Relaxed),
   )
}

fn lighter(url: &str, face: u32, picture: u32, still: bool, gifs: bool) -> Option<String> {
   let rest = url
      .strip_prefix("https://cdn.discordapp.com/")
      .or_else(|| url.strip_prefix("https://media.discordapp.net/"))
      .or_else(|| url.strip_prefix("https://images-ext-1.discordapp.net/"))
      .or_else(|| url.strip_prefix("https://images-ext-2.discordapp.net/"))?;
   let (path, query) = url.split_once('?').unwrap_or((url, ""));
   let kind = rest.split('/').next().unwrap_or_default();
   let banner = matches!(kind, "banners" | "splashes" | "discovery-splashes" | "home-headers");
   let mut path = path.to_owned();
   let sent = matches!(kind, "attachments" | "external" | "ephemeral-attachments");
   // A moving one by its kind of file: its first picture is there as WebP.
   if still
      && !sent
      && kind != "stickers"
      && let Some(stem) = path.strip_suffix(".gif")
   {
      path = format!("{stem}.webp");
   }
   // The same for one in a message, where Discord asks for it like this too.
   let frozen = gifs && sent && path.ends_with(".gif") && !query.contains("format=");
   let of = |name: &str| {
      query.split('&').find_map(|pair| pair.strip_prefix(name)?.strip_prefix('=')?.parse::<f32>().ok())
   };
   // A message's picture keeps its shape.
   let most = of("width").unwrap_or(0.0).max(of("height").unwrap_or(0.0));
   let part = if picture > 0 && most > picture as f32 { picture as f32 / most } else { 1.0 };
   let face = if banner { face * 6 } else { face };
   let query = query
      .split('&')
      .filter(|pair| !pair.is_empty())
      .map(|pair| {
         let Some((name, value)) = pair.split_once('=') else {
            return pair.to_owned();
         };
         match (name, value.parse::<f32>()) {
            ("animated", _) if still => "animated=false".to_owned(),
            ("size", Ok(size)) if face > 0 && size > face as f32 => {
               // Only these sizes are there.
               let size = [16, 32, 48, 64, 80, 96, 128, 256, 300, 480, 512].into_iter().find(|size| *size >= face);
               format!("size={}", size.unwrap_or(512))
            },
            ("width" | "height", Ok(length)) if part < 1.0 => format!("{name}={}", (length * part).round().max(1.0)),
            _ => pair.to_owned(),
         }
      })
      .chain(frozen.then(|| "format=webp".to_owned()))
      .collect::<Vec<_>>()
      .join("&");
   let next = if query.is_empty() { path } else { format!("{path}?{query}") };
   (next != url).then_some(next)
}

/// Gives back what is free but held: every half minute with the theme and every
/// two without, and what was not used lately once nobody looks at Discord, 20
/// seconds after with the theme and a minute without.
fn tidy() {
   let (mut round, mut behind) = (0_u32, 0_u32);
   loop {
      std::thread::sleep(Duration::from_secs(10));
      let on = ON.load(Ordering::Relaxed);
      round = round.wrapping_add(1);
      behind = if os::in_front() { 0 } else { behind + 1 };
      let away = behind == if on { 2 } else { 6 };
      if away || round.is_multiple_of(if on { 3 } else { 12 }) {
         os::free_heaps();
         TRIM.store(true, Ordering::Relaxed);
         crate::accessories::invalidate_discord_windows();
      }
      if away || (on && behind > 2 && behind.is_multiple_of(18)) {
         // What was just given back is gone first.
         std::thread::sleep(Duration::from_secs(1));
         os::free_pages();
      }
   }
}

#[cfg(windows)]
pub use os::watch_device;

#[cfg(windows)]
mod os {
   use std::{
      ffi::c_void,
      sync::{
         Mutex,
         PoisonError,
         atomic::{
            AtomicUsize,
            Ordering,
         },
      },
   };

   type CreateDevice = unsafe extern "system" fn(
      *mut c_void,
      i32,
      *mut c_void,
      u32,
      *const i32,
      u32,
      u32,
      *mut *mut c_void,
      *mut i32,
      *mut *mut c_void,
   ) -> i32;

   static CREATE: AtomicUsize = AtomicUsize::new(0);
   /// Discord's graphics devices, each counted as held by us.
   static DEVICES: Mutex<Vec<usize>> = Mutex::new(Vec::new());

   #[repr(C)]
   struct Guid(u32, u16, u16, [u8; 8]);
   /// `IDXGIDevice3`.
   static DXGI_DEVICE_3: Guid = Guid(0x6007_896C, 0x3244, 0x4AFD, [0xBF, 0x18, 0xA6, 0xD3, 0xBE, 0xDA, 0x50, 0x23]);

   /// Function `at` of the COM object `this`.
   ///
   /// # Safety
   ///
   /// `this` is a live COM object with that many functions.
   unsafe fn method(this: usize, at: usize) -> usize {
      // SAFETY: the caller's object starts with the address of its functions.
      unsafe { *(*(this as *const *const usize)).add(at) }
   }

   unsafe extern "system" fn created(
      adapter: *mut c_void,
      driver: i32,
      software: *mut c_void,
      flags: u32,
      levels: *const i32,
      count: u32,
      version: u32,
      device: *mut *mut c_void,
      level: *mut i32,
      context: *mut *mut c_void,
   ) -> i32 {
      // SAFETY: `watch_device` stored the slot's own function first.
      let original: CreateDevice = unsafe { std::mem::transmute(CREATE.load(Ordering::Acquire)) };
      // SAFETY: the caller's own arguments.
      let result = unsafe {
         original(adapter, driver, software, flags, levels, count, version, device, level, context)
      };
      // SAFETY: on success a device asked for is a COM object there.
      if result >= 0 && !device.is_null() && unsafe { !(*device).is_null() } {
         let mut devices = DEVICES.lock().unwrap_or_else(PoisonError::into_inner);
         if devices.len() < 4 {
            let mut dxgi = 0_usize;
            // SAFETY: `IUnknown::QueryInterface` of the new device, which
            // counts the answer as held.
            let found = unsafe {
               let query: unsafe extern "system" fn(usize, *const Guid, *mut usize) -> i32 =
                  std::mem::transmute(method(*device as usize, 0));
               query(*device as usize, &raw const DXGI_DEVICE_3, &raw mut dxgi)
            };
            if found >= 0 && dxgi != 0 {
               devices.push(dxgi);
            }
         }
      }
      result
   }

   /// Learns Discord's graphics device as it makes it.
   pub fn watch_device() {
      let Some(slot) = crate::no_tracking::dns::import_slot("d3d11.dll", "D3D11CreateDevice") else {
         log::warn!("low memory: Discord doesn't make its graphics device the known way");
         return;
      };
      // SAFETY: the slot holds the address Windows resolved for it.
      CREATE.store(unsafe { *(slot as *const usize) }, Ordering::Release);
      // SAFETY: an aligned word of the import table; both values take the same
      // arguments.
      if let Err(err) = unsafe { phoenix_hook::image::swap_words(&[(slot, created as *const () as usize)]) } {
         log::warn!("low memory: {err}");
      }
   }

   /// The graphics driver gives back the memory it keeps for later uploads.
   pub fn trim() {
      for device in DEVICES.lock().unwrap_or_else(PoisonError::into_inner).iter() {
         // SAFETY: `IDXGIDevice3::Trim` of a device held since it was made.
         unsafe {
            let trim: unsafe extern "system" fn(usize) = std::mem::transmute(method(*device, 17));
            trim(*device);
         }
      }
   }

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn HeapSetInformation(heap: *mut c_void, class: i32, about: *const c_void, length: usize) -> i32;
      fn GetCurrentProcess() -> *mut c_void;
      fn GetCurrentProcessId() -> u32;
      fn K32EmptyWorkingSet(process: *mut c_void) -> i32;
   }
   #[link(name = "user32")]
   unsafe extern "system" {
      fn GetForegroundWindow() -> *mut c_void;
      fn GetWindowThreadProcessId(window: *mut c_void, process: *mut u32) -> u32;
   }

   pub fn in_front() -> bool {
      let mut process = 0;
      // SAFETY: `process` is this call's own.
      unsafe {
         GetWindowThreadProcessId(GetForegroundWindow(), &raw mut process);
         process == GetCurrentProcessId()
      }
   }

   /// How much memory Discord has asked Windows for, in MB.
   pub fn used_mb() -> u32 {
      #[link(name = "kernel32")]
      unsafe extern "system" {
         fn K32GetProcessMemoryInfo(process: *mut c_void, about: *mut [usize; 10], size: u32) -> i32;
      }
      // `PROCESS_MEMORY_COUNTERS_EX`: two 32-bit numbers, then nine sizes, the
      // last the private one.
      let mut about = [0_usize; 10];
      let size = size_of_val(&about) as u32;
      about[0] = size as usize;
      // SAFETY: `about` is as large as it says.
      unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &raw mut about, size) };
      (about[9] >> 20) as u32
   }

   /// Every heap of the process gives back what it keeps for later.
   pub fn free_heaps() {
      const OPTIMIZE_RESOURCES: i32 = 3;
      // Its version and no flags.
      let about = [1_u32, 0];
      // SAFETY: documented for no heap in particular, with `about` as it asks.
      unsafe { HeapSetInformation(std::ptr::null_mut(), OPTIMIZE_RESOURCES, about.as_ptr().cast(), size_of_val(&about)) };
   }

   /// What is not used goes out of the PC's memory, and comes back when it is.
   pub fn free_pages() {
      // SAFETY: this process's own handle.
      unsafe { K32EmptyWorkingSet(GetCurrentProcess()) };
   }
}

#[cfg(not(windows))]
mod os {
   pub const fn in_front() -> bool {
      true
   }
   pub const fn used_mb() -> u32 {
      400
   }
   pub const fn trim() {}
   pub const fn free_heaps() {}
   pub const fn free_pages() {}
}

#[cfg(test)]
mod tests {
   use super::lighter;

   #[test]
   fn pictures_get_lighter() {
      let cdn = "https://cdn.discordapp.com/";
      for (from, to) in [
         ("avatars/1/a_b.webp?animated=true&size=160", Some("avatars/1/a_b.webp?animated=false&size=48")),
         ("avatars/1/a_b.gif?size=32", Some("avatars/1/a_b.webp?size=32")),
         ("avatars/1/b.webp?size=32", None),
         ("banners/1/b.webp?size=600", Some("banners/1/b.webp?size=300")),
         ("attachments/1/2/a.png?ex=1&width=800&height=400", Some("attachments/1/2/a.png?ex=1&width=280&height=140")),
         ("attachments/1/2/a.gif?ex=1", Some("attachments/1/2/a.gif?ex=1&format=webp")),
         ("attachments/1/2/a.gif?ex=1&format=webp", None),
      ] {
         assert_eq!(lighter(&format!("{cdn}{from}"), 48, 280, true, true), to.map(|to| format!("{cdn}{to}")), "{from}");
      }
      assert_eq!(lighter("https://example.com/a.gif?size=600", 48, 280, true, true), None);
   }
}
