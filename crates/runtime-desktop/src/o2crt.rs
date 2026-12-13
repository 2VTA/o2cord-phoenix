//! o2cord: what its RetroTerminal and VHS themes draw over Discord, which a
//! theme's colours cannot do: scanlines, grain, the darker corners of a tube,
//! the terminal font and the boot screen. Each has its setting under the
//! theme's settings button. [`crate::server_look`] draws it, from the one hook
//! on the workspace.
//!
//! The pictures are made here and are tiny, and nothing moves once the boot
//! screen is gone, so it costs next to nothing.

use std::{
   path::PathBuf,
   ptr,
   sync::{
      Arc,
      Mutex,
      Once,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicU32,
         Ordering,
      },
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
   scan:     u8,
   grain:    u8,
   curve:    u8,
   retro:    bool,
   boot:     bool,
   /// Brightness dips, on RetroTerminal.
   flicker:  u8,
   /// The bright band rolling down, on RetroTerminal.
   line:     bool,
   /// The tape's noise: a band rolling up, and the torn strip at the bottom.
   tracking: bool,
   /// Whether what moves stops while Discord isn't in front.
   pause:    bool,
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
   let on = |name: &str, default: bool| {
      picked.get(name).and_then(serde_json::Value::as_bool).unwrap_or(default)
   };
   // The originals' own defaults.
   Some(Look {
      scan: number(&picked, "scanlines", if retro { 30 } else { 35 }),
      grain: number(&picked, "grain", if retro { 10 } else { 30 }),
      curve: number(&picked, "curvature", if retro { 20 } else { 40 }),
      retro,
      boot: retro && on("boot", true),
      flicker: if retro { number(&picked, "flicker", 10) } else { 0 },
      line: retro && on("glowline", false),
      tracking: !retro && on("tracking", true),
      pause: on("unfocused", true),
   })
}

// ---------------------------------------------------------------------------
// What moves. The window is drawn again only when the next frame differs.

/// How long one round of the flicker, the line and the tape's band takes.
const FLICKER_ROUND: u128 = 3700;
const LINE_ROUND: u128 = 7000;
const BAND_ROUND: u128 = 11000;
/// The tape's band crosses the screen in this much of its round.
const BAND_RUNS: u128 = 1430;
/// When in its round, in percent, the flicker takes which strength.
const FLICKER: [(u128, f32); 11] = [
   (0, 0.0), (6, 1.0), (7, 0.2), (31, 0.7), (32, 0.0), (58, 0.5), (59, 0.0), (83, 1.0), (84, 0.3),
   (85, 0.0), (100, 0.0),
];

static SHOWING: Mutex<Option<Look>> = Mutex::new(None);

fn since_start() -> u128 {
   static START: OnceLock<Instant> = OnceLock::new();
   START.get_or_init(Instant::now).elapsed().as_millis()
}

/// The last keyframe passed, as CSS `steps(1)` holds it.
fn flicker_at(now: u128) -> f32 {
   let percent = (now % FLICKER_ROUND) * 100 / FLICKER_ROUND;
   FLICKER
      .iter()
      .rev()
      .find(|(at, _)| *at <= percent)
      .map_or(0.0, |(_, strength)| *strength)
}

/// How far the tape's band is through its crossing, while it is crossing.
fn band_at(now: u128) -> Option<f32> {
   let into = now % BAND_ROUND;
   (into < BAND_RUNS).then(|| into as f32 / BAND_RUNS as f32)
}

/// What tells one frame of what moves from the next.
fn frame(look: &Look, now: u128) -> (u32, u128, u128) {
   let flicker = if look.flicker > 0 { (flicker_at(now) * 10.0) as u32 } else { 0 };
   let line = if look.line { (now % LINE_ROUND) / 50 } else { 0 };
   let band = if look.tracking { band_at(now).map_or(0, |_| 1 + (now % BAND_ROUND) / 33) } else { 0 };
   (flicker, line, band)
}

/// Whether Discord is the window in front.
#[cfg(windows)]
fn in_front() -> bool {
   #[link(name = "user32")]
   unsafe extern "system" {
      fn GetForegroundWindow() -> isize;
      fn GetWindowThreadProcessId(window: isize, process: *mut u32) -> u32;
   }
   let mut process = 0;
   // SAFETY: takes nothing, then a window handle and this call's own number.
   unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &raw mut process) };
   process == std::process::id()
}

#[cfg(not(windows))]
fn in_front() -> bool {
   true
}

/// Keeps what is showing for the thread that moves it, which starts the first
/// time there is something to move.
fn follow_motion(look: Option<Look>) {
   static STARTED: Once = Once::new();
   *SHOWING.lock().unwrap_or_else(PoisonError::into_inner) = look;
   if !look.is_some_and(|look| look.flicker > 0 || look.line || look.tracking) {
      return;
   }
   STARTED.call_once(|| {
      let _ = std::thread::Builder::new().name("o2cord-motion".to_owned()).spawn(|| {
         let mut last = (0, 0, 0);
         loop {
            let look = *SHOWING.lock().unwrap_or_else(PoisonError::into_inner);
            let moving = look.filter(|look| {
               (look.flicker > 0 || look.line || look.tracking) && (!look.pause || in_front())
            });
            let Some(look) = moving else {
               std::thread::sleep(Duration::from_millis(400));
               continue;
            };
            let now = frame(&look, since_start());
            if now != last {
               last = now;
               crate::modal::force_redraw();
            }
            std::thread::sleep(Duration::from_millis(33));
         }
      });
   });
}

/// The flicker, the rolling line and the tape's noise, as they are now.
fn motion_layers(whole: &mut RawDiv, look: &Look) -> Option<()> {
   let now = since_start();
   let high = HEIGHT.load(Ordering::Relaxed) as f32;
   let flicker = flicker_at(now) * f32::from(look.flicker) / 100.0 * 0.35;
   if flicker > 0.001 {
      let mut dip = gpui::div_any(gpui::layer(0.0, Some([0.0, 0.0, 0.0, flicker]))?)?;
      gpui::push_any(whole, &mut dip);
   }
   if look.line {
      let text = mana_theme::read_token("text-default")
         .map_or([0.085, 1.0, 0.5, 1.0], |color| mana_theme::color_to_hsla(color, Some(1.0)));
      // From above the screen to below it, faint at its edges.
      let top = high * (-0.3 + 1.6 * (now % LINE_ROUND) as f32 / LINE_ROUND as f32);
      let slice = high * 0.22 / 5.0;
      for (at, alpha) in [0.015, 0.045, 0.07, 0.045, 0.015].into_iter().enumerate() {
         let color = [text[0], text[1], text[2], alpha];
         let mut band = gpui::div_any(gpui::band(top + at as f32 * slice, slice, color)?)?;
         gpui::push_any(whole, &mut band);
      }
   }
   if look.tracking {
      // The torn strip along the bottom edge of a tape.
      let mut head = gpui::div_any(gpui::band(high - 6.0, 6.0, [0.0, 0.0, 1.0, 0.12])?)?;
      gpui::push_any(whole, &mut head);
      if let Some(through) = band_at(now) {
         let tall = high * 0.07;
         let top = high - (high + tall) * through;
         for (at, alpha) in [0.03, 0.07, 0.11, 0.05].into_iter().enumerate() {
            let slice = tall / 4.0;
            let color = [0.0, 0.0, 1.0, alpha];
            let mut band = gpui::div_any(gpui::band(top + at as f32 * slice, slice, color)?)?;
            gpui::push_any(whole, &mut band);
         }
      }
   }
   Some(())
}

// ---------------------------------------------------------------------------
// VHS's picture behind Discord, drawn by [`crate::server_look`].

const TAPE: &str = "o2cord/tape/";
const TAPE_STILL: &str = "o2cord-vhs-background.png";
const TAPE_MOVING: &str = "o2cord-vhs-background.gif";
/// A still picture is kept no larger than this: about six megabytes decoded.
const TAPE_KEPT: (u32, u32) = (1600, 1000);

#[derive(Clone, PartialEq)]
pub struct Tape {
   /// The picture's address.
   pub url:   String,
   /// How dark it is laid over, and how solid the panels stay over it.
   pub dim:   f32,
   pub solid: f32,
}

static BEHIND: Mutex<Option<Tape>> = Mutex::new(None);

pub fn tape() -> Option<Tape> {
   BEHIND.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

fn tape_picture() -> Option<(PathBuf, String)> {
   [(TAPE_MOVING, "gif"), (TAPE_STILL, "png")].into_iter().find_map(|(name, kind)| {
      let path = file(name);
      let written = std::fs::metadata(&path)
         .ok()?
         .modified()
         .ok()?
         .duration_since(std::time::UNIX_EPOCH)
         .ok()?
         .as_secs();
      Some((path, format!("{TAPE}{written}.{kind}")))
   })
}

/// Looks again at what goes behind Discord, and has the panels made
/// see-through or solid again when that changed.
fn follow_tape() {
   let next = mana_theme::active_file().filter(|file| file == VHS).and_then(|file| {
      let picked = mana_theme::theme_settings(&file);
      let (_, url) = tape_picture()?;
      let strength = f32::from(number(&picked, "background", 40)) / 100.0;
      Some(Tape {
         url,
         dim: 0.85 - strength * 0.75,
         solid: f32::from(number(&picked, "panels", 34).clamp(10, 90)) / 100.0,
      })
   });
   let mut slot = BEHIND.lock().unwrap_or_else(PoisonError::into_inner);
   if *slot != next {
      *slot = next;
      drop(slot);
      mana_theme::tint_changed();
   }
}

/// The background picture's address, for its small view in the settings.
pub fn background_shown() -> Option<(String, u32, u32)> {
   let (path, url) = tape_picture()?;
   let (wide, high) = image::image_dimensions(path).ok()?;
   Some((url, wide, high))
}

pub fn forget_background() {
   remove(&[TAPE_STILL, TAPE_MOVING]);
   crate::modal::force_redraw();
}

/// Takes the picture at `from` for behind Discord.
pub fn take_background(from: &std::path::Path) -> Result<(), String> {
   let size = std::fs::metadata(from).map_err(|err| err.to_string())?.len();
   if size > LARGEST {
      return Err("that file is over 8 MB".to_owned());
   }
   if from.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("gif")) {
      let (wide, high) = image::image_dimensions(from).map_err(|err| err.to_string())?;
      if wide > 1000 || high > 1000 {
         return Err("that GIF is larger than 1000 pixels".to_owned());
      }
      std::fs::copy(from, file(TAPE_MOVING)).map_err(|err| err.to_string())?;
      remove(&[TAPE_STILL]);
   } else {
      let picture = image::open(from).map_err(|_| "that file is not a picture".to_owned())?;
      let picture = if picture.width() > TAPE_KEPT.0 || picture.height() > TAPE_KEPT.1 {
         picture.thumbnail(TAPE_KEPT.0, TAPE_KEPT.1)
      } else {
         picture
      };
      picture.save(file(TAPE_STILL)).map_err(|err| err.to_string())?;
      remove(&[TAPE_MOVING]);
   }
   crate::modal::force_redraw();
   Ok(())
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
   if let Some(high) = window_height() {
      HEIGHT.store(high as u32, Ordering::Relaxed);
   }
   let look = look();
   start_boot(look.is_some_and(|look| look.boot));
   follow_motion(look);
   follow_tape();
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
   screen_layers(&mut whole, &look);
   if look.retro {
      let _ = boot_layer(&mut whole);
   }
   gpui::write_any(whole, out);
   Some(())
}

/// The tube over what is in `whole`: scanlines, grain, corners and what moves.
fn screen_layers(whole: &mut RawDiv, look: &Look) {
   if look.scan > 0
      && let Some(mut lines) = picture(&format!("scan/{}", look.scan), gpui::W_FULL, gpui::gpui_px(SCAN_HIGH as f32))
   {
      let _ = lines_layer(whole, &mut lines);
   }
   if look.grain > 0 {
      let _ = grain_layer(whole, look.grain);
   }
   if look.curve > 0
      && let Some(mut corners) = picture(&format!("corners/{}", look.curve), gpui::W_FULL, gpui::W_FULL)
   {
      let _ = lines_layer(whole, &mut corners);
   }
   let _ = motion_layers(whole, look);
}

/// `picture` with a profile's shade over it.
pub fn shaded(mut picture: RawAnyElement) -> Option<RawAnyElement> {
   let mut shade = gpui::stretched_any(&format!("{PREFIX}shade/100.png"), gpui::W_FULL, gpui::W_FULL)?;
   let mut over = gpui::clipped_layer()?;
   gpui::push_any(&mut over, &mut shade);
   let mut both = gpui::layer(0.0, None)?;
   gpui::push_any(&mut both, &mut picture);
   gpui::push_any(&mut both, &mut gpui::div_any(over)?);
   gpui::div_any(both)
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

// The boot screen: shown once, when Discord starts with RetroTerminal on. What
// is in its middle is one's own: words, or a picture.

/// How long a line of text takes to come, and a row of a picture.
const TEXT_STEP: f32 = 0.16;
const ART_STEP: f32 = 0.03;
/// How long the finished screen stays, longer for one that moves.
const HOLD: f32 = 1.6;
const HOLD_MOVING: f32 = 3.5;
/// The files in the themes folder that hold one's own: the words, or a picture.
const WORDS_FILE: &str = "o2cord-boot.txt";
const STILL_FILE: &str = "o2cord-boot.png";
const MOVING_FILE: &str = "o2cord-boot.gif";
/// A still picture is kept no larger than this, so it costs little memory.
const KEPT: (u32, u32) = (800, 500);
/// The largest file taken.
const LARGEST: u64 = 8 * 1024 * 1024;
/// Characters across and rows of a picture made of letters.
const COLS: u32 = 72;
const ROWS: u32 = 46;
const OWN: &str = "o2cord/boot/";

enum Row {
   Text(String),
   /// Painted: each piece with its colour, or the theme's.
   Runs(Vec<(String, Option<u32>)>),
   Picture { source: String, width: f32, height: f32, moving: bool },
}

struct Boot {
   started: Instant,
   /// Each row with when it shows, in seconds.
   rows:    Vec<(Row, f32)>,
   size:    f32,
   hold:    f32,
}

static BOOT: Mutex<Option<Arc<Boot>>> = Mutex::new(None);
/// The window's height as the last render saw it, which a preview started
/// from another thread can't ask for.
static HEIGHT: AtomicU32 = AtomicU32::new(800);

fn playing() -> Option<Arc<Boot>> {
   BOOT.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// The first render decides whether there is one.
fn start_boot(on: bool) {
   static FIRST: Once = Once::new();
   FIRST.call_once(|| {
      if on {
         play();
      }
   });
}

fn play() {
   let boot = Arc::new(boot());
   let ends = boot.rows.last().map_or(0.0, |row| row.1) + boot.hold;
   *BOOT.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&boot));
   let spawned = std::thread::Builder::new()
      .name("o2cord-boot".to_owned())
      .spawn(move || {
         // Until it is over, or another one took its place.
         let mine = || playing().is_some_and(|now| Arc::ptr_eq(&now, &boot));
         while boot.started.elapsed().as_secs_f32() < ends && mine() {
            std::thread::sleep(Duration::from_millis(90));
            redraw();
         }
         if mine() {
            *BOOT.lock().unwrap_or_else(PoisonError::into_inner) = None;
            redraw();
         }
      });
   if spawned.is_err() {
      *BOOT.lock().unwrap_or_else(PoisonError::into_inner) = None;
      return;
   }
   log::info!("o2crt: loading screen");
}

fn redraw() {
   crate::modal::refresh_overlays();
   crate::modal::force_redraw();
}

/// Plays the loading screen now, switched on or not.
pub fn preview() -> Result<(), &'static str> {
   if !look().is_some_and(|look| look.retro) {
      return Err("Turn RetroTerminal on first, then preview");
   }
   play();
   redraw();
   Ok(())
}

/// Puts the theme's effects, and the loading screen while it plays, over
/// `whole`: Settings draws over the workspace, so it needs its own.
pub fn on_top(whole: &mut RawDiv) {
   if let Some(look) = look() {
      screen_layers(whole, &look);
   }
   let _ = boot_layer(whole);
}

/// Whether there is anything to put over Settings.
pub fn covers() -> bool {
   playing().is_some() || look().is_some()
}

const LOGO: &str = include_str!("../themes/o2cord-logo.txt");
const ART: &str = include_str!("../themes/o2cord-art.txt");

fn file(name: &str) -> PathBuf {
   crate::looks::themes_dir().join(name)
}

/// One's own picture, the moving one first.
fn own_picture() -> Option<(PathBuf, bool)> {
   [(MOVING_FILE, true), (STILL_FILE, false)]
      .into_iter()
      .map(|(name, moving)| (file(name), moving))
      .find(|(path, _)| path.is_file())
}

/// Whether the picture shows as itself, or as letters.
fn as_picture() -> bool {
   mana_theme::theme_settings(RETRO)
      .get("art")
      .and_then(serde_json::Value::as_str)
      == Some("Picture")
}

fn boot() -> Boot {
   let height = HEIGHT.load(Ordering::Relaxed) as f32;
   let build = format!("O2CORD BIOS  build {}", crate::o2update::BUILD);
   let own = own_picture();
   let moving = own.as_ref().is_some_and(|own| own.1);
   let shown = own.as_ref().filter(|_| as_picture()).and_then(|(path, moving)| {
      let (wide, high) = image::image_dimensions(path).ok()?;
      let tall = (height * 0.38).min(high.max(120) as f32);
      let width = (tall * wide as f32 / high.max(1) as f32).min(720.0);
      let written = std::fs::metadata(path)
         .and_then(|meta| meta.modified())
         .ok()
         .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
         .map_or(0, |since| since.as_secs());
      let kind = path.extension()?.to_str()?;
      Some(Row::Picture {
         source: format!("{OWN}{written}.{kind}"),
         width,
         height: tall,
         moving: *moving,
      })
   });
   let art = shown.is_none().then(art_text);
   let mut rows = Vec::new();
   let mut at = 0.0;
   let mut add = |row: Row, step: f32| {
      at += step;
      rows.push((row, at));
   };
   let text = |line: &str| Row::Text(if line.is_empty() { " ".to_owned() } else { line.to_owned() });
   for line in LOGO.lines() {
      add(text(line), ART_STEP);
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
      add(text(line), TEXT_STEP);
   }
   let mut picture_high = 0.0;
   match shown {
      Some(picture) => {
         if let Row::Picture { height, .. } = &picture {
            picture_high = *height;
         }
         add(picture, TEXT_STEP);
      },
      None => {
         let art = art.unwrap_or_default();
         let paint = crate::o2paint::saved(&art);
         for (at, line) in art.lines().take(120).enumerate() {
            let line = line.trim_end();
            let row = match paint.as_ref().and_then(|paint| paint.get(at)) {
               Some(spots) if !line.is_empty() => Row::Runs(crate::o2paint::runs(line, spots)),
               _ => text(line),
            };
            add(row, ART_STEP);
         }
      },
   }
   add(text(""), TEXT_STEP);
   add(text("C:\\>_"), TEXT_STEP);
   // Small enough for every line to fit the window.
   let size = ((height - 64.0 - picture_high) / (rows.len() as f32 * 1.2)).clamp(5.0, 18.0);
   Boot {
      started: Instant::now(),
      rows,
      size,
      hold: if moving { HOLD_MOVING } else { HOLD },
   }
}

/// The letters in the middle of the loading screen: one's own picture or
/// words, or o2cord's picture.
pub fn art_text() -> String {
   let own = match own_picture() {
      Some((path, _)) => image::open(path).ok().map(|picture| letters(&picture)),
      None => std::fs::read_to_string(file(WORDS_FILE)).ok(),
   };
   own.unwrap_or_else(|| ART.to_owned())
}

/// The window's height, as the last render saw it.
pub fn screen_high() -> f32 {
   HEIGHT.load(Ordering::Relaxed) as f32
}

/// One's own picture's address and size, when it shows as itself.
pub fn shown_picture() -> Option<(String, u32, u32)> {
   let (path, _) = own_picture().filter(|_| as_picture())?;
   let (wide, high) = image::image_dimensions(&path).ok()?;
   let kind = path.extension()?.to_str()?;
   let written = std::fs::metadata(&path)
      .and_then(|meta| meta.modified())
      .ok()
      .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
      .map_or(0, |since| since.as_secs());
   Some((format!("{OWN}{written}.{kind}"), wide, high))
}

/// Shows one's own picture as letters from now on, which can be painted.
pub fn show_as_letters() -> Result<bool, String> {
   if shown_picture().is_none() {
      return Ok(false);
   }
   let mut picked = mana_theme::theme_settings(RETRO);
   picked.insert("art".to_owned(), serde_json::Value::String("Letters".to_owned()));
   mana_theme::set_theme_settings(RETRO, picked)?;
   Ok(true)
}

/// `picture` as braille characters, each a block of 2 by 4 dots, lit where it
/// is bright. What the old RetroTerminal did with a chosen picture.
fn letters(picture: &image::DynamicImage) -> String {
   const DOTS: [[u32; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
   let (wide, high) = (picture.width().max(1), picture.height().max(1));
   let mut cols = COLS;
   let mut rows = (cols * high / wide / 2).max(1);
   if rows > ROWS {
      rows = ROWS;
      cols = (rows * 2 * wide / high).clamp(1, COLS);
   }
   let (across, down) = (cols * 2, rows * 4);
   let small = picture
      .resize_exact(across, down, image::imageops::FilterType::Triangle)
      .to_rgba8();
   let mut gray: Vec<f32> = small
      .pixels()
      .map(|pixel| {
         let [r, g, b, a] = pixel.0.map(f32::from);
         (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0 * (a / 255.0)
      })
      .collect();
   let (across, down) = (across as usize, down as usize);
   let mut lit = vec![false; gray.len()];
   for y in 0..down {
      for x in 0..across {
         let i = y * across + x;
         let on = gray[i] >= 0.5;
         lit[i] = on;
         let off = gray[i] - f32::from(u8::from(on));
         if x + 1 < across {
            gray[i + 1] += off * 7.0 / 16.0;
         }
         if y + 1 < down {
            if x > 0 {
               gray[i + across - 1] += off * 3.0 / 16.0;
            }
            gray[i + across] += off * 5.0 / 16.0;
            if x + 1 < across {
               gray[i + across + 1] += off / 16.0;
            }
         }
      }
   }
   let mut out = String::new();
   for row in 0..rows as usize {
      for col in 0..cols as usize {
         let mut bits = 0;
         for (dy, dots) in DOTS.iter().enumerate() {
            for (dx, dot) in dots.iter().enumerate() {
               if lit[(row * 4 + dy) * across + col * 2 + dx] {
                  bits |= dot;
               }
            }
         }
         out.push(char::from_u32(0x2800 + bits).unwrap_or(' '));
      }
      out.push('\n');
   }
   out
}

/// What one wrote, when it is short enough to edit in a text box.
pub fn words() -> String {
   std::fs::read_to_string(file(WORDS_FILE))
      .ok()
      .filter(|words| words.lines().count() <= 12 && words.len() <= 1000)
      .unwrap_or_default()
}

/// What the loading screen has in its middle now, in words.
pub fn art_shown() -> &'static str {
   if own_picture().is_some() {
      "your picture"
   } else if file(WORDS_FILE).is_file() {
      "your own words"
   } else {
      "o2cord's picture"
   }
}

fn remove(names: &[&str]) {
   for name in names {
      let _ = std::fs::remove_file(file(name));
   }
}

/// Puts `words` in the loading screen, or o2cord's picture back when empty.
pub fn set_words(words: &str) -> Result<(), String> {
   if words.trim().is_empty() {
      remove(&[WORDS_FILE]);
      return Ok(());
   }
   std::fs::write(file(WORDS_FILE), words).map_err(|err| err.to_string())?;
   remove(&[STILL_FILE, MOVING_FILE]);
   Ok(())
}

/// Back to o2cord's picture.
pub fn forget_art() {
   remove(&[WORDS_FILE, STILL_FILE, MOVING_FILE]);
}

/// Takes the picture or text file at `from` for the loading screen.
pub fn take_art(from: &std::path::Path) -> Result<(), String> {
   let size = std::fs::metadata(from).map_err(|err| err.to_string())?.len();
   if size > LARGEST {
      return Err("that file is over 8 MB".to_owned());
   }
   let kind = from
      .extension()
      .and_then(|kind| kind.to_str())
      .map(str::to_ascii_lowercase)
      .unwrap_or_default();
   match kind.as_str() {
      "txt" => {
         let words = std::fs::read_to_string(from).map_err(|err| err.to_string())?;
         set_words(&words)
      },
      // Kept as it is, so it still moves.
      "gif" => {
         let (wide, high) = image::image_dimensions(from).map_err(|err| err.to_string())?;
         if wide > 1000 || high > 1000 {
            return Err("that GIF is larger than 1000 pixels".to_owned());
         }
         std::fs::copy(from, file(MOVING_FILE)).map_err(|err| err.to_string())?;
         remove(&[WORDS_FILE, STILL_FILE]);
         Ok(())
      },
      _ => {
         let picture = image::open(from).map_err(|_| "that file is not a picture".to_owned())?;
         let picture = if picture.width() > KEPT.0 || picture.height() > KEPT.1 {
            picture.thumbnail(KEPT.0, KEPT.1)
         } else {
            picture
         };
         picture.save(file(STILL_FILE)).map_err(|err| err.to_string())?;
         remove(&[WORDS_FILE, MOVING_FILE]);
         Ok(())
      },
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
   let boot = playing()?;
   let since = boot.started.elapsed().as_secs_f32();
   if since > boot.rows.last()?.1 + boot.hold {
      return Some(());
   }
   let color = |name: &str, or: [f32; 4]| {
      mana_theme::read_token(name).map_or(or, |color| mana_theme::color_to_hsla(color, Some(1.0)))
   };
   let back = color("background-base-lowest", [0.0, 0.0, 0.0, 1.0]);
   let text = color("text-default", [0.085, 1.0, 0.5, 1.0]);
   let mut screen = gpui::layer(0.0, Some(back))?;
   let mut column = gpui::v_stack(0.0)?;
   for (row, at) in &boot.rows {
      if *at > since {
         break;
      }
      match row {
         Row::Text(line) => column = gpui::push_div(column, gpui::line(line, text, boot.size)?),
         Row::Runs(runs) => {
            let mut line = gpui::h_row(0.0, false)?;
            for (piece, color) in runs {
               let color = color.map_or(text, |color| gpui::argb_to_hsla(0xFF00_0000 | color));
               line = gpui::push_div(line, gpui::line(piece, color, boot.size)?);
            }
            column = gpui::push_div(column, line);
         },
         Row::Picture { source, width, height, moving } => {
            let mut picture = gpui::picture_any(source, *width, *height, *moving)?;
            gpui::push_any(&mut column, &mut picture);
         },
      }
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
   if let Some(tape) = path.strip_prefix(TAPE) {
      let name = if tape.ends_with(".gif") { TAPE_MOVING } else { TAPE_STILL };
      return std::fs::read(file(name)).ok();
   }
   if let Some(own) = path.strip_prefix(OWN) {
      let name = if own.ends_with(".gif") { MOVING_FILE } else { STILL_FILE };
      return std::fs::read(file(name)).ok();
   }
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
      // What o2cord lays over a profile's picture: the picture at 60%, darker
      // at the top and the bottom, so what is written on it can be read.
      "shade" => Some(png(2, 256, |_, y| {
         let down = y as f32 / 255.0;
         let dim = if down < 0.28 {
            0.5 - 0.35 * down / 0.28
         } else if down < 0.62 {
            0.15
         } else {
            0.15 + 0.30 * (down - 0.62) / 0.38
         };
         [0, (strength * (1.0 - 0.6 * (1.0 - dim)) * 255.0) as u8]
      })),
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

   #[test]
   fn what_moves_follows_the_originals_timing() {
      assert!(flicker_at(0).abs() < 0.01);
      assert!((flicker_at(FLICKER_ROUND * 6 / 100 + 5) - 1.0).abs() < 0.01);
      assert!(band_at(0).is_some() && band_at(5000).is_none());
      let still = Look { grain: 1, ..Look::default() };
      assert_eq!(frame(&still, 10), frame(&still, 5000));
   }

   #[test]
   fn a_picture_becomes_letters() {
      let half = image::RgbaImage::from_fn(200, 100, |x, _| {
         image::Rgba(if x < 100 { [255, 255, 255, 255] } else { [0, 0, 0, 255] })
      });
      let art = letters(&image::DynamicImage::ImageRgba8(half));
      let rows: Vec<_> = art.lines().collect();
      assert_eq!(rows.len(), 18);
      assert_eq!(rows[0].chars().count(), 72);
      assert!(rows[0].starts_with('\u{28FF}') && rows[0].ends_with('\u{2800}'));
   }
}
