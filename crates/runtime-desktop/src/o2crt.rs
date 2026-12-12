//! o2cord: what its RetroTerminal and VHS themes draw over Discord, which a
//! theme's colours cannot do: scanlines, grain, the darker corners of a tube,
//! the terminal font and the boot screen. Each has its setting under the
//! theme's settings button. [`crate::server_look`] draws it, from the one hook
//! on the workspace.
//!
//! The pictures are made here and are tiny, and nothing moves once the boot
//! screen is gone, so it costs next to nothing.

use std::{
   ptr,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
   },
   time::{
      Duration,
      Instant,
   },
};

use crate::{
   gpui::{
      self,
      RawAnyElement,
      RawDiv,
   },
   gpui_font,
   mana_theme,
};

const RETRO: &str = "o2cord-retro.theme.css";
const VHS: &str = "o2cord-vhs.theme.css";
const PREFIX: &str = "o2cord/crt/";

/// A grain picture's side, and how many of them are laid across and down.
const GRAIN: usize = 512;
const GRAIN_ACROSS: usize = 5;
const GRAIN_DOWN: usize = 3;
/// The scanline picture's height, taller than any window.
const SCAN_HIGH: usize = 2160;

#[derive(Clone, Copy, Default)]
struct Look {
   scan:   u8,
   grain:  u8,
   curve:  u8,
   retro:  bool,
   boot:   bool,
}

fn number(picked: &phoenix_themes::Picked, name: &str, default: u8) -> u8 {
   picked
      .get(name)
      .and_then(serde_json::Value::as_f64)
      .map_or(default, |value| value.clamp(0.0, 100.0).round() as u8)
}

fn look() -> Option<Look> {
   let file = mana_theme::active_file()?;
   let retro = file == RETRO;
   if !retro && file != VHS {
      return None;
   }
   let picked = mana_theme::theme_settings(&file);
   Some(Look {
      scan: number(&picked, "scanlines", 30),
      grain: number(&picked, "grain", if retro { 10 } else { 14 }),
      curve: number(&picked, "curvature", if retro { 20 } else { 14 }),
      retro,
      boot: retro && picked.get("boot").and_then(serde_json::Value::as_bool).unwrap_or(true),
   })
}

/// The font the showing theme wants, or none.
fn font() -> Option<&'static str> {
   let file = mana_theme::active_file().filter(|file| file == RETRO)?;
   let picked = mana_theme::theme_settings(&file);
   let wanted = picked.get("font").and_then(serde_json::Value::as_str).unwrap_or("VT323");
   let installed = installed_vt323();
   match wanted {
      "Discord_Font" => None,
      "Cascadia_Mono" => Some("Cascadia Mono"),
      "VT323" if installed => Some("VT323"),
      _ => Some("Consolas"),
   }
}

fn installed_vt323() -> bool {
   static FOUND: OnceLock<bool> = OnceLock::new();
   *FOUND.get_or_init(|| gpui_font::families().iter().any(|name| name == "VT323"))
}

/// Puts the theme's font in, and takes it out again when the theme goes. A
/// font a plugin set stays as it is while no theme of ours asks for one.
fn follow_font() {
   static OURS: Mutex<Option<&'static str>> = Mutex::new(None);
   let wanted = font();
   let mut ours = OURS.lock().unwrap_or_else(PoisonError::into_inner);
   if *ours == wanted {
      return;
   }
   match wanted {
      Some(name) => gpui_font::set(name, name),
      None => gpui_font::clear(),
   }
   *ours = wanted;
   drop(ours);
   crate::modal::force_redraw();
}

/// Whether there is something to draw. Called on every render of the
/// workspace, which also keeps the font right.
pub fn wanted() -> bool {
   follow_font();
   let look = look();
   start_boot(look.is_some_and(|look| look.boot));
   look.is_some()
}

/// Puts what the theme draws over the element at `out`.
///
/// # Safety
///
/// `out` holds a live `AnyElement`, and this is inside a render's
/// [`gpui::with_app`].
pub unsafe fn over(out: *mut RawAnyElement) -> Option<()> {
   let look = look()?;
   let mut whole = gpui::whole()?;
   // SAFETY: the caller's element, which moves into the box or goes back.
   let mut view = unsafe { ptr::read(out) };
   if !gpui::push_any(&mut whole, &mut view) {
      // SAFETY: it was not moved.
      unsafe { ptr::write(out, view) };
      return None;
   }
   if look.scan > 0
      && let Some(mut lines) = picture(&format!("scan/{}", look.scan), gpui::W_FULL, gpui::gpui_px(SCAN_HIGH as f32))
   {
      let _ = lines_layer(&mut whole, &mut lines);
   }
   if look.grain > 0 {
      let _ = grain_layer(&mut whole, look.grain);
   }
   if look.curve > 0
      && let Some(mut corners) = picture(&format!("corners/{}", look.curve), gpui::W_FULL, gpui::W_FULL)
   {
      let _ = lines_layer(&mut whole, &mut corners);
   }
   if look.retro {
      let _ = boot_layer(&mut whole);
   }
   gpui::write_any(whole, out);
   Some(())
}

fn picture(name: &str, width: u64, height: u64) -> Option<RawAnyElement> {
   gpui::stretched_any(&format!("{PREFIX}{name}.png"), width, height)
}

fn lines_layer(whole: &mut RawDiv, image: &mut RawAnyElement) -> Option<()> {
   let mut layer = gpui::clipped_layer()?;
   gpui::push_any(&mut layer, image);
   let mut layer = gpui::div_any(layer)?;
   gpui::push_any(whole, &mut layer);
   Some(())
}

fn grain_layer(whole: &mut RawDiv, strength: u8) -> Option<()> {
   let mut layer = gpui::clipped_layer()?;
   let side = gpui::gpui_px(GRAIN as f32);
   for row in 0..GRAIN_DOWN {
      for column in 0..GRAIN_ACROSS {
         let mut tile = gpui::placed((column * GRAIN) as f32, (row * GRAIN) as f32)?;
         let mut image = picture(&format!("grain/{strength}"), side, side)?;
         gpui::push_any(&mut tile, &mut image);
         let mut tile = gpui::div_any(tile)?;
         gpui::push_any(&mut layer, &mut tile);
      }
   }
   let mut layer = gpui::div_any(layer)?;
   gpui::push_any(whole, &mut layer);
   Some(())
}

// The boot screen: shown once, when Discord starts with RetroTerminal on.

/// How long a line of text takes to come, and a row of a picture.
const TEXT_STEP: f32 = 0.16;
const ART_STEP: f32 = 0.03;
/// How long the finished screen stays.
const HOLD: f32 = 1.6;

struct Boot {
   started: Instant,
   /// Each line with when it shows, in seconds.
   lines:   Vec<(String, f32)>,
   size:    f32,
}

static BOOT: OnceLock<Option<Boot>> = OnceLock::new();

/// The first render decides whether there is one.
fn start_boot(on: bool) {
   BOOT.get_or_init(|| {
      let boot = on.then(boot)?;
      let ends = boot.lines.last().map_or(0.0, |line| line.1) + HOLD;
      std::thread::Builder::new()
         .name("o2cord-boot".to_owned())
         .spawn(move || {
            let started = Instant::now();
            while started.elapsed().as_secs_f32() < ends + 0.3 {
               std::thread::sleep(Duration::from_millis(90));
               crate::modal::force_redraw();
            }
         })
         .ok()?;
      Some(boot)
   });
}

const LOGO: &str = include_str!("../themes/o2cord-logo.txt");
const ART: &str = include_str!("../themes/o2cord-art.txt");

fn boot() -> Boot {
   // A picture of one's own goes in this file in the themes folder.
   let own = std::fs::read_to_string(crate::looks::themes_dir().join("o2cord-boot.txt")).ok();
   let art = own.as_deref().unwrap_or(ART);
   let build = format!("O2CORD BIOS  build {}", crate::o2update::BUILD);
   let mut lines = Vec::new();
   let mut at = 0.0;
   let mut add = |text: &str, step: f32| {
      at += step;
      lines.push((if text.is_empty() { " ".to_owned() } else { text.to_owned() }, at));
   };
   for line in LOGO.lines() {
      add(line, ART_STEP);
   }
   for line in [
      "",
      &build,
      "(C) o2cord. All rights reserved.",
      "",
      "Memory test ........... 640K OK",
      "Loading DISCORD.EXE ...... OK",
      "Connecting to gateway ...",
      "",
   ] {
      add(line, TEXT_STEP);
   }
   for line in art.lines() {
      add(line.trim_end(), ART_STEP);
   }
   add("", TEXT_STEP);
   add("C:\\>_", TEXT_STEP);
   // Small enough for every line to fit the window.
   let size = (window_height().map_or(800.0, |high| high - 64.0) / (lines.len() as f32 * 1.2))
      .clamp(5.0, 18.0);
   Boot {
      started: Instant::now(),
      lines,
      size,
   }
}

/// The height of Discord's window, in the pixels its sizes are in.
#[cfg(windows)]
fn window_height() -> Option<f32> {
   #[link(name = "user32")]
   unsafe extern "system" {
      fn GetActiveWindow() -> isize;
      fn GetClientRect(window: isize, area: *mut [i32; 4]) -> i32;
      fn GetDpiForWindow(window: isize) -> u32;
   }
   // SAFETY: takes nothing, on the thread that draws.
   let window = unsafe { GetActiveWindow() };
   let mut area = [0_i32; 4];
   // SAFETY: `area` is this call's own, a `RECT` as four numbers.
   if window == 0 || unsafe { GetClientRect(window, &raw mut area) } == 0 {
      return None;
   }
   // SAFETY: a window of this thread's.
   let dpi = unsafe { GetDpiForWindow(window) }.max(96);
   Some((area[3] - area[1]) as f32 * 96.0 / dpi as f32).filter(|&high| high > 200.0)
}

#[cfg(not(windows))]
fn window_height() -> Option<f32> {
   None
}

fn boot_layer(whole: &mut RawDiv) -> Option<()> {
   let boot = BOOT.get()?.as_ref()?;
   let since = boot.started.elapsed().as_secs_f32();
   if since > boot.lines.last()?.1 + HOLD {
      return Some(());
   }
   let color = |name: &str, or: [f32; 4]| {
      mana_theme::read_token(name).map_or(or, |color| mana_theme::color_to_hsla(color, Some(1.0)))
   };
   let back = color("background-base-lowest", [0.0, 0.0, 0.0, 1.0]);
   let text = color("text-default", [0.085, 1.0, 0.5, 1.0]);
   let mut screen = gpui::layer(0.0, Some(back))?;
   let mut column = gpui::v_stack(0.0)?;
   for (line, at) in &boot.lines {
      if *at > since {
         break;
      }
      let row = gpui::line(line, text, boot.size)?;
      column = gpui::push_div(column, row);
   }
   let mut corner = gpui::div_any(gpui::push_div(gpui::placed(32.0, 24.0)?, column))?;
   gpui::push_any(&mut screen, &mut corner);
   let mut screen = gpui::div_any(screen)?;
   gpui::push_any(whole, &mut screen);
   Some(())
}

// The pictures.

/// The file behind an asset path of one of these pictures.
pub fn asset(path: &str) -> Option<Vec<u8>> {
   let (kind, strength) = path.strip_prefix(PREFIX)?.strip_suffix(".png")?.split_once('/')?;
   let strength = f32::from(strength.parse::<u8>().ok()?.min(100)) / 100.0;
   match kind {
      // A dark row every third, under clear ones.
      "scan" => Some(png(4, SCAN_HIGH, |_, y| {
         [0, if y % 3 == 2 { (strength * 0.7 * 255.0) as u8 } else { 0 }]
      })),
      "grain" => Some(png(GRAIN, GRAIN, |x, y| {
         let mut mixed = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
         mixed ^= mixed >> 15;
         mixed = mixed.wrapping_mul(0x2C1B_3C6D);
         mixed ^= mixed >> 13;
         [mixed as u8, (strength * 0.35 * 255.0) as u8]
      })),
      // Clear in the middle, dark toward the corners.
      "corners" => Some(png(256, 256, |x, y| {
         let (dx, dy) = ((x as f32 - 127.5) / 127.5, (y as f32 - 127.5) / 127.5);
         let out = (dx * dx + dy * dy).sqrt() / std::f32::consts::SQRT_2;
         let from = 1.0 - strength * 0.45;
         let part = ((out - from) / (1.0 - from).max(0.01)).clamp(0.0, 1.0);
         [0, (part * (0.25 + strength * 0.6) * 255.0) as u8]
      })),
      _ => None,
   }
}

/// A gray and alpha PNG, its data stored as it is.
fn png(width: usize, height: usize, pixel: impl Fn(usize, usize) -> [u8; 2]) -> Vec<u8> {
   let mut raw = Vec::with_capacity(height * (1 + width * 2));
   for y in 0..height {
      raw.push(0);
      for x in 0..width {
         raw.extend(pixel(x, y));
      }
   }
   let mut packed = vec![0x78, 0x01];
   let mut blocks = raw.chunks(0xFFFF).peekable();
   while let Some(block) = blocks.next() {
      let length = block.len() as u16;
      packed.push(u8::from(blocks.peek().is_none()));
      packed.extend(length.to_le_bytes());
      packed.extend((!length).to_le_bytes());
      packed.extend_from_slice(block);
   }
   let (mut low, mut high) = (1_u32, 0_u32);
   for &byte in &raw {
      low = (low + u32::from(byte)) % 65521;
      high = (high + low) % 65521;
   }
   packed.extend(((high << 16) | low).to_be_bytes());

   let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
   let mut head = Vec::new();
   head.extend((width as u32).to_be_bytes());
   head.extend((height as u32).to_be_bytes());
   head.extend([8, 4, 0, 0, 0]);
   for (name, data) in [(b"IHDR", &head[..]), (b"IDAT", &packed[..]), (b"IEND", &[][..])] {
      out.extend((data.len() as u32).to_be_bytes());
      let from = out.len();
      out.extend_from_slice(name);
      out.extend_from_slice(data);
      let mut sum = !0_u32;
      for &byte in &out[from..] {
         sum ^= u32::from(byte);
         for _ in 0..8 {
            sum = (sum >> 1) ^ (0xEDB8_8320 & (sum & 1).wrapping_neg());
         }
      }
      out.extend((!sum).to_be_bytes());
   }
   out
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn pictures_are_pngs_and_small() {
      for (path, limit) in [
         ("o2cord/crt/scan/30.png", 40_000),
         ("o2cord/crt/grain/10.png", 540_000),
         ("o2cord/crt/corners/20.png", 140_000),
      ] {
         let file = asset(path).expect(path);
         assert_eq!(&file[1..4], b"PNG", "{path}");
         assert!(file.len() < limit, "{path}: {}", file.len());
      }
      assert!(asset("o2cord/crt/else/1.png").is_none());
      assert!(asset("sunbird/icons/a.png").is_none());
   }
}
