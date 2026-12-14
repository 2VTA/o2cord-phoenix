//! o2cord: what its SplatInk theme does that a table of colours cannot. Ink
//! soaked into the server list, the channels, the chat and the members, the
//! two characters behind the messages, the heads, the two together behind the
//! friends, the loading screen, and the splash where one clicks or sends.
//!
//! Made after o2cord's `splatInk` plugin, with its places, sizes and numbers.
//! For two accounts only. The pictures are files next to the themes and only
//! those on screen are read. Splats are drawn from numbers into one-coloured
//! shapes, a byte for a dot.
//!
//! It all lies under Discord, whose panels let some of it through. Where the
//! panels are is read from what was drawn: each surface gets an opacity of its
//! own, so its rectangle can be told from every other one ([`watch`]). Nothing
//! here moves by itself, so a Discord that stands still draws nothing anew.

use std::{
   fmt::Write as _,
   path::PathBuf,
   ptr,
   sync::{
      Mutex,
      Once,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicU64,
         Ordering,
      },
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_themes::Color;

use crate::{
   gpui::{
      self,
      RawAnyElement,
      RawDiv,
   },
   mana_theme,
};

pub const FILE: &str = "o2cord-splatink.theme.css";
const CSS: &str = include_str!("../themes/private/o2cord-splatink.theme.css");
/// Whose it is. Nobody else sees the theme or gets its file.
const ACCOUNTS: [u64; 2] = [719_085_334_989_897_750, 1_542_531_988_727_140_477];
const PREFIX: &str = "o2cord/ink/";

/// Whether who is signed in may have it. Asked in every frame, so it is looked
/// up again only now and then.
pub fn allowed() -> bool {
   const FRESH: Duration = Duration::from_secs(5);
   static KNOWN: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
   let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some((at, allowed)) = *known
      && at.elapsed() < FRESH
   {
      return allowed;
   }
   let allowed = phoenix_runtime::account::current_user().is_some_and(|user| ACCOUNTS.contains(&user));
   *known = Some((Instant::now(), allowed));
   allowed
}

// ---------------------------------------------------------------------------
// Settings.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
   a:    Color,
   b:    Color,
   base: Color,
}

const fn hex(rgb: u32) -> Color {
   Color::rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

const fn ink(a: u32, b: u32, base: u32) -> Ink {
   Ink { a: hex(a), b: hex(b), base: hex(base) }
}

const SISTERS: Ink = ink(0x00F2_2D9A, 0x00B6_F01F, 0x0012_0C26);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
   ink:      Ink,
   /// How far the greys go into the night colour, 0 to 1, or none of the
   /// colours at all.
   strength: Option<f32>,
   splats:   bool,
   chat:     bool,
   sides:    bool,
   size:     f32,
   /// How much shows behind the messages, 0.1 to 1.
   visible:  f32,
   heads:    bool,
   head:     f32,
   friends:  bool,
   loading:  bool,
   logo:     bool,
   click:    bool,
   send:     bool,
   minutes:  u64,
}

/// What [`follow`] last found. Colours are laid on while the theme's own state
/// is held, so nothing of it may be asked then.
static LOOK: Mutex<Option<Look>> = Mutex::new(None);

/// What the theme is set to, while it is the one showing for one of its
/// accounts.
pub fn look() -> Option<Look> {
   *LOOK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Looks again at what is picked. Called on every render of the workspace.
pub fn follow() {
   write();
   let next = (mana_theme::active_file().as_deref() == Some(FILE) && allowed())
      .then(|| read(&mana_theme::theme_settings(FILE)));
   let mut slot = LOOK.lock().unwrap_or_else(PoisonError::into_inner);
   if *slot == next {
      return;
   }
   *slot = next;
   drop(slot);
   WATCHING.store(next.is_some(), Ordering::Relaxed);
   PANELS.lock().unwrap_or_else(PoisonError::into_inner).clear();
   mana_theme::tint_changed();
}

fn read(picked: &phoenix_themes::Picked) -> Look {
   let on = |name: &str| picked.get(name).and_then(serde_json::Value::as_bool).unwrap_or(true);
   let asked = |name: &str| picked.get(name).and_then(serde_json::Value::as_bool).unwrap_or(false);
   #[expect(clippy::cast_possible_truncation, reason = "a small number")]
   let number = |name: &str, low: f64, high: f64, or: f64| {
      picked.get(name).and_then(serde_json::Value::as_f64).unwrap_or(or).clamp(low, high) as f32
   };
   let word = |name: &str| picked.get(name).and_then(serde_json::Value::as_str).unwrap_or("");
   let colors = match word("ink") {
      "Orange_and_blue" => ink(0x00FF_6A10, 0x003A_63FF, 0x000D_0F26),
      "Purple_and_yellow" => ink(0x0094_40FF, 0x00E6_FF1F, 0x0010_0A20),
      "Turquoise_and_red" => ink(0x0014_E0C4, 0x00FF_3A5E, 0x0007_1A20),
      _ => SISTERS,
   };
   #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "1 to 30")]
   let minutes = number("minutes", 1.0, 30.0, 5.0) as u64;
   Look {
      ink: colors,
      strength: (word("ink") != "Discord_colours").then(|| number("strength", 0.0, 100.0, 75.0) / 100.0),
      splats: on("splats"),
      chat: on("characters"),
      sides: word("place") == "One_on_each_side",
      size: number("size", 20.0, 80.0, 55.0) / 100.0,
      visible: number("visibility", 10.0, 100.0, 45.0) / 100.0,
      heads: on("heads"),
      head: number("head", 40.0, 180.0, 100.0),
      friends: on("together"),
      loading: asked("loading"),
      logo: asked("logo"),
      // What moves draws Discord again for as long as it lasts, so only for who asks.
      click: asked("click"),
      send: asked("send"),
      minutes,
   }
}

/// Writes the theme for its accounts, once it is known who is signed in.
fn write() {
   static DONE: AtomicBool = AtomicBool::new(false);
   if DONE.load(Ordering::Relaxed) || !allowed() {
      return;
   }
   DONE.store(true, Ordering::Relaxed);
   let path = folder().join(FILE);
   if std::fs::read_to_string(&path).is_ok_and(|have| have == CSS) {
      return;
   }
   if let Err(err) = std::fs::write(&path, CSS) {
      log::warn!("splatink: {err}");
   }
}

fn folder() -> PathBuf {
   crate::looks::themes_dir()
}

// ---------------------------------------------------------------------------
// Colours: every one Discord has goes through this, as in the original.

fn hsl(color: Color) -> [f32; 3] {
   let hsla = color.to_hsla();
   [hsla.h * 360.0, hsla.s, hsla.l]
}

#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a byte")]
fn byte(value: f32) -> u8 {
   value.clamp(0.0, 255.0).round() as u8
}

fn from_hsl([h, s, l]: [f32; 3], a: u8) -> Color {
   let reach = s * l.min(1.0 - l);
   let part = |n: f32| {
      let k = (n + h / 30.0) % 12.0;
      byte((l - reach * (k - 3.0).min(9.0 - k).min(1.0).max(-1.0)) * 255.0)
   };
   Color::rgba(part(0.0), part(8.0), part(4.0), a)
}

/// Greys lean into the night colour, Discord's blurple becomes the first ink
/// and its link blue the second. The rest keeps its meaning.
fn inked(color: Color, ink: &Ink, strength: f32) -> Color {
   let [h, s, l] = hsl(color);
   if s < 0.22 {
      let night = hsl(ink.base)[0];
      let light = if l < 0.3 { l + 0.045 * (1.0 - l / 0.3) + 0.02 } else { l };
      let to = from_hsl([night, if l < 0.5 { 0.5 } else { 0.22 }, light], color.a);
      let mix = |from: u8, to: u8| byte(f32::from(from) + (f32::from(to) - f32::from(from)) * strength);
      return Color::rgba(mix(color.r, to.r), mix(color.g, to.g), mix(color.b, to.b), color.a);
   }
   if (190.0..265.0).contains(&h) {
      let [th, ts, tl] = hsl(if h < 215.0 { ink.b } else { ink.a });
      return from_hsl([th, ts, ((l - 0.6) * 0.8 + tl).clamp(0.12, 0.92)], color.a);
   }
   color
}

/// What becomes of each of Discord's colours, or nothing while another theme
/// shows.
pub fn recolor() -> Option<impl Fn(Color) -> Color> {
   let look = look()?;
   let strength = look.strength?;
   Some(move |color| inked(color, &look.ink, strength))
}

/// Colours with a place of their own: the scroll bars are the first ink.
pub fn named() -> Option<[(&'static str, Color); 2]> {
   let thumb = look()?.ink.a.with_alpha(140);
   Some([("scrollbar-auto-thumb", thumb), ("scrollbar-thin-thumb", thumb)])
}

// ---------------------------------------------------------------------------
// Where the panels are.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Panel {
   /// Whose account it is, under the server list and the channels.
   Account,
   Channels,
   Chat,
   Members,
   Friends,
}

/// Discord's surfaces and the opacity each is drawn with, in 255ths: next to
/// nothing, as they lie on one another and what is behind is all drawn here.
/// No two are the same, so a rectangle of one can be told by it.
const OPACITIES: [(&str, u8); 7] = [
   ("app-frame-background", 0),
   ("background-base-lowest", LOWEST),
   ("background-base-lower", LOWER),
   ("background-base-low", 5),
   ("chat-background", 6),
   ("chat-background-default", 7),
   ("home-background", 8),
];
const LOWEST: u8 = 2;
const LOWER: u8 = 3;

/// The surfaces to see through, for [`crate::server_look::tints`].
pub fn tints() -> Option<[(&'static str, f32); 7]> {
   look().map(|_| OPACITIES.map(|(name, part)| (name, (f32::from(part) + 0.5) / 255.0)))
}

/// Left, top, width and height, in pixels of the window's own.
type Area = [f32; 4];
type Panels = Vec<(Panel, Area)>;

/// Where the panels were in the last frame.
static PANELS: Mutex<Panels> = Mutex::new(Vec::new());
static WATCHING: AtomicBool = AtomicBool::new(false);

/// Looks through the quads about to be drawn, `size` bytes each, for the
/// panels. Only a panel that moved has the window drawn again: anything else,
/// like what scrolls in one, is none of this.
pub fn watch(quads: &mut [u8], size: usize) {
   const BOUNDS: usize = 8;
   const ALPHA: usize = 60;
   const SOLID: f32 = 0.985;
   /// No side panel is wider, and no middle one narrower.
   const WIDE: f32 = 430.0;
   if !WATCHING.load(Ordering::Relaxed) {
      return;
   }
   let float = |item: &[u8], at: usize| item[at..at + 4].try_into().map_or(0.0, f32::from_le_bytes);
   let scale = crate::o2crt::window_scale();
   let rail = crate::sidebar::rail_width();
   let mut channels: Option<Area> = None;
   let mut middle: Option<Area> = None;
   let mut side: Option<Area> = None;
   let mut account: Option<f32> = None;
   for item in quads.chunks_exact_mut(size) {
      let alpha = float(item, ALPHA) * 255.0;
      let is = |part: u8| (alpha - f32::from(part)).abs() < 0.3;
      let solid = (alpha - 255.0 * SOLID).abs() < 0.3;
      if solid || OPACITIES.iter().any(|&(_, part)| is(part)) {
         let [left, top, wide, high] = [0, 4, 8, 12].map(|at| float(item, BOUNDS + at) / scale);
         // The account's panel lies over the end of the lists, so nothing may
         // show through it.
         if left < 14.0 && wide > rail + 90.0 && wide < WIDE + rail && (30.0..330.0).contains(&high) && top > 100.0 {
            item[ALPHA..ALPHA + 4].copy_from_slice(&SOLID.to_le_bytes());
            account = Some(account.map_or(top, |known| known.min(top)).round());
            continue;
         }
      }
      if !is(LOWEST) && !is(LOWER) {
         continue;
      }
      let area = [0, 4, 8, 12].map(|at| (float(item, BOUNDS + at) / scale).round());
      let [left, _, wide, high] = area;
      if wide < 150.0 || high < 250.0 || left < rail - 4.0 {
         continue;
      }
      let slot = if wide < WIDE && left < rail + 12.0 {
         &mut channels
      } else if wide >= WIDE && is(LOWER) {
         &mut middle
      } else if wide < WIDE && is(LOWER) && middle.is_some_and(|middle| left + wide > middle[0] + middle[2] - 4.0) {
         &mut side
      } else {
         continue;
      };
      // The largest there is of each.
      if slot.is_none_or(|known| known[2] * known[3] < wide * high) {
         *slot = Some(area);
      }
   }
   // Another window of Discord's, like a popped out call, has no middle.
   let Some([left, top, wide, high]) = middle else {
      return;
   };
   // Below the channel's own bar, and beside the members.
   let bar = side.map_or(top + 49.0, |side| side[1]);
   let wide = side.map_or(wide, |side| side[0] - left);
   let friends = phoenix_runtime::pictures::friends();
   let mut found: Panels = vec![(if friends { Panel::Friends } else { Panel::Chat }, [left, bar, wide, top + high - bar])];
   found.extend(channels.map(|area| (Panel::Channels, area)));
   // Beside the friends is who plays what, which stays plain.
   found.extend(side.filter(|_| !friends).map(|area| (Panel::Members, area)));
   found.extend(account.map(|top| (Panel::Account, [0.0, top, 0.0, 0.0])));
   let mut panels = PANELS.lock().unwrap_or_else(PoisonError::into_inner);
   if *panels != found {
      log::debug!("splatink: {found:?}");
      *panels = found;
      drop(panels);
      // From a thread of its own: this is the middle of a frame.
      crate::accessories::invalidate_discord_windows();
   }
}

fn panels() -> Panels {
   PANELS.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

// ---------------------------------------------------------------------------
// Pictures.

/// The files for `place`: `o2cord-ink-<place>-1.png` and on.
fn files(place: &str) -> Vec<PathBuf> {
   (1..=9)
      .map(|index| folder().join(format!("o2cord-ink-{place}-{index}.png")))
      .filter(|path| path.is_file())
      .collect()
}

#[derive(Clone)]
struct Picture {
   url:    String,
   aspect: f32,
}

type Known = Vec<(&'static str, Instant, Vec<Picture>)>;
static KNOWN: Mutex<Known> = Mutex::new(Vec::new());

/// The picture of `place` at this time: with several, each has its turn.
fn picture(place: &'static str, minutes: u64) -> Option<Picture> {
   const FRESH: Duration = Duration::from_secs(60);
   let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
   if known.iter().find(|one| one.0 == place).is_none_or(|one| one.1.elapsed() > FRESH) {
      known.retain(|one| one.0 != place);
      let pictures = files(place)
         .into_iter()
         .filter_map(|path| {
            let (wide, high) = image::image_dimensions(&path).ok()?;
            let written = path
               .metadata()
               .and_then(|meta| meta.modified())
               .ok()?
               .duration_since(std::time::UNIX_EPOCH)
               .ok()?
               .as_secs();
            Some(Picture {
               url:    format!("{PREFIX}{written}/{}", path.file_name()?.to_str()?),
               aspect: wide as f32 / high.max(1) as f32,
            })
         })
         .collect();
      known.push((place, Instant::now(), pictures));
   }
   let pictures = &known.iter().find(|one| one.0 == place)?.2;
   let turn = gpui::now_ms() / 60_000 / minutes.max(1);
   pictures.get(usize::try_from(turn).ok()? % pictures.len().max(1)).cloned()
}

/// The places a picture can be put in, and what each is called.
pub const PLACES: [(&str, &str); 6] = [
   ("left", "Left character (chat)"),
   ("right", "Right character (chat)"),
   ("headLeft", "Head in the server list"),
   ("headRight", "Head in the member list"),
   ("together", "The two together (friends)"),
   ("loading", "Loading screen"),
];

/// How high a picture in each place is kept: more would only be memory.
fn kept(place: &str) -> u32 {
   match place {
      "headLeft" => 110,
      "headRight" => 180,
      "left" | "right" => 860,
      _ => 640,
   }
}

/// Adds the picture at `from` to `place`.
pub fn add(place: &str, from: &std::path::Path) -> Result<(), String> {
   if std::fs::metadata(from).map_err(|err| err.to_string())?.len() > crate::server_look::LARGEST {
      return Err("that picture is over 25 MB".to_owned());
   }
   let picture = image::open(from).map_err(|_| "that file is not a picture".to_owned())?;
   let high = kept(place);
   let picture = if picture.height() > high {
      let wide = u64::from(picture.width()) * u64::from(high) / u64::from(picture.height());
      picture.resize_exact(
         u32::try_from(wide.max(1)).unwrap_or(high),
         high,
         image::imageops::FilterType::Lanczos3,
      )
   } else {
      picture
   };
   let file = (1..=9)
      .map(|index| folder().join(format!("o2cord-ink-{place}-{index}.png")))
      .find(|path| !path.exists())
      .ok_or("this place has nine pictures already")?;
   picture.to_rgba8().save(file).map_err(|err| err.to_string())?;
   look_again();
   Ok(())
}

/// Takes every picture of `place` away.
pub fn clear(place: &str) {
   for file in files(place) {
      let _ = std::fs::remove_file(file);
   }
   look_again();
}

pub fn count(place: &str) -> usize {
   files(place).len()
}

fn look_again() {
   KNOWN.lock().unwrap_or_else(PoisonError::into_inner).clear();
   crate::modal::force_redraw();
}

/// The file behind an asset path of ours.
pub fn asset(path: &str) -> Option<Vec<u8>> {
   let rest = path.strip_prefix(PREFIX)?;
   if let Some(seed) = rest.strip_prefix("splat/").and_then(|seed| seed.strip_suffix(".svg")) {
      return Some(splat_svg(seed.parse().ok()?).into_bytes());
   }
   if let Some(name) = rest.strip_prefix("logo/").and_then(|name| name.strip_suffix(".svg")) {
      let (layer, turn) = name.split_once('-')?;
      return Some(logo_svg(layer, turn.parse().ok()?).into_bytes());
   }
   let name = rest.split_once('/')?.1;
   (name.starts_with("o2cord-ink-") && !name.contains(['/', '\\', ':']))
      .then(|| std::fs::read(folder().join(name)).ok())
      .flatten()
}

// ---------------------------------------------------------------------------
// Splats, drawn from numbers: the same seed is the same splat as in o2cord.

struct Seeded(u32);

impl Seeded {
   fn next(&mut self) -> f64 {
      self.0 = self.0.wrapping_add(0x6D2B_79F5);
      let mut t = self.0;
      t = (t ^ (t >> 15)).wrapping_mul(t | 1);
      t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
      f64::from(t ^ (t >> 14)) / 4_294_967_296.0
   }

   #[expect(clippy::cast_possible_truncation, reason = "a small number")]
   fn small(&mut self) -> f32 {
      self.next() as f32
   }
}

fn splat_shape(seed: u32) -> String {
   const R: f64 = 46.0;
   const N: usize = 16;
   const TURN: f64 = std::f64::consts::PI * 2.0;
   let mut random = Seeded(seed);
   let points: Vec<[f64; 2]> = (0..N)
      .map(|i| {
         #[expect(clippy::cast_precision_loss, reason = "sixteen")]
         let angle = i as f64 / N as f64 * TURN + random.next() * 0.18;
         let mut r = R * (0.78 + random.next() * 0.32);
         if random.next() < 0.22 {
            r *= 1.32 + random.next() * 0.3;
         }
         [100.0 + angle.cos() * r, 100.0 + angle.sin() * r]
      })
      .collect();
   let mut out = format!("<path d=\"M{:.1},{:.1}", points[0][0], points[0][1]);
   for i in 0..N {
      let [before, from, to, after] = [(i + N - 1) % N, i, (i + 1) % N, (i + 2) % N].map(|at| points[at]);
      let _ = write!(
         out,
         "C{:.1},{:.1} {:.1},{:.1} {:.1},{:.1}",
         from[0] + (to[0] - before[0]) / 6.0,
         from[1] + (to[1] - before[1]) / 6.0,
         to[0] - (after[0] - from[0]) / 6.0,
         to[1] - (after[1] - from[1]) / 6.0,
         to[0],
         to[1]
      );
   }
   out.push_str("Z\"/>");
   #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "under ten")]
   let count = 5 + (random.next() * 5.0) as usize;
   for _ in 0..count {
      let angle = random.next() * TURN;
      let far = R * (1.25 + random.next() * 0.75);
      let r = R * (0.05 + random.next() * 0.13);
      let _ = write!(
         out,
         "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"{r:.1}\"/>",
         100.0 + angle.cos() * far,
         100.0 + angle.sin() * far
      );
   }
   let x = 100.0 + (random.next() - 0.5) * R;
   let long = R * (0.6 + random.next() * 0.6);
   let _ = write!(
      out,
      "<rect x=\"{:.1}\" y=\"123.0\" width=\"10\" height=\"{long:.1}\" rx=\"5\"/><circle cx=\"{x:.1}\" cy=\"{:.1}\" r=\"8\"/>",
      x - 5.0,
      123.0 + long
   );
   out
}

const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"200\" viewBox=\"0 0 200 200\">";

fn splat_svg(seed: u32) -> String {
   format!("{SVG}<g fill=\"#000\">{}</g></svg>", splat_shape(seed))
}

/// How many pictures the logo's turn has.
const TURNS: u32 = 24;

/// One of the logo's three layers at `turn` of [`TURNS`], turned and squashed.
fn logo_svg(layer: &str, turn: u32) -> String {
   // The original's steps, a quarter of the turn each.
   const SQUASH: [[f64; 2]; 5] = [[1.0, 1.0], [1.1, 0.9], [0.92, 1.08], [1.08, 0.94], [1.0, 1.0]];
   let part = f64::from(turn % TURNS) / f64::from(TURNS) * 4.0;
   #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "under four")]
   let step = (part as usize).min(3);
   // Eased in and out of every step, as CSS does.
   let inside = part.fract();
   let eased = inside * inside * (3.0 - 2.0 * inside);
   #[expect(clippy::cast_precision_loss, reason = "under four")]
   let angle = (step as f64 + eased) * 90.0;
   let squash = [0, 1].map(|axis| SQUASH[step][axis] + (SQUASH[step + 1][axis] - SQUASH[step][axis]) * eased);
   let inner = match layer {
      "b" => format!(
         "<g transform=\"translate(100 100) rotate(35) scale(1.08) translate(-100 -100)\">{}</g>",
         splat_shape(90)
      ),
      "a" => format!(
         "<g transform=\"translate(100 100) scale(0.86) translate(-100 -100)\">{}</g>",
         splat_shape(91)
      ),
      _ => "<ellipse cx=\"84\" cy=\"80\" rx=\"14\" ry=\"9\" transform=\"rotate(-30 84 80)\"/><circle cx=\"104\" cy=\"70\" r=\"4.5\"/>".to_owned(),
   };
   format!(
      "{SVG}<g fill=\"#000\" transform=\"translate(100 100) rotate({angle:.1}) scale({:.3} {:.3}) translate(-100 -100)\">{inner}</g></svg>",
      squash[0], squash[1]
   )
}

// ---------------------------------------------------------------------------
// Drawing.

fn color_of(color: Color, alpha: f32) -> [f32; 4] {
   mana_theme::color_to_hsla(color, Some(alpha))
}

fn put(into: &mut RawDiv, left: f32, top: f32, mut what: RawAnyElement) -> Option<()> {
   let mut at = gpui::placed(left, top)?;
   gpui::push_any(&mut at, &mut what);
   let mut at = gpui::div_any(at)?;
   gpui::push_any(into, &mut at);
   Some(())
}

/// A splat of `size` whose box starts at `at`.
fn splat(into: &mut RawDiv, seed: u32, color: Color, alpha: f32, at: [f32; 2], size: f32) -> Option<()> {
   let path = gpui::intern_str(&format!("{PREFIX}splat/{seed}.svg"));
   put(into, at[0], at[1], gpui::svg_any(path, gpui::gpui_px(size), color_of(color, alpha.min(1.0)))?)
}

/// `picture` in `area`.
fn show(into: &mut RawDiv, picture: &Picture, [left, top, wide, high]: Area) -> Option<()> {
   put(into, left, top, gpui::image_any(&picture.url, wide, high, 0.0)?)
}

/// Puts the ink behind the element at `out`.
///
/// # Safety
///
/// `out` holds a live `AnyElement`, and this is inside a render's
/// [`gpui::with_app`].
pub unsafe fn behind(out: *mut RawAnyElement) -> Option<()> {
   let look = look()?;
   let window = crate::o2crt::window_size()?;
   let solid = |name: &str| {
      let color = mana_theme::own_token(name).unwrap_or(look.ink.base);
      color_of(look.strength.map_or(color, |strength| inked(color, &look.ink, strength)), 1.0)
   };
   let mut scene = gpui::layer(0.0, Some(solid("background-base-lowest")))?;
   let _ = server_list(&mut scene, &look, window);
   for (panel, area) in panels() {
      let name = match panel {
         Panel::Account => continue,
         Panel::Channels | Panel::Members => "background-base-lowest",
         Panel::Chat | Panel::Friends => "background-base-lower",
      };
      let mut part = gpui::window_part(area, Some(solid(name)))?;
      let _ = match panel {
         Panel::Account => None,
         Panel::Channels => channels(&mut part, &look, area),
         Panel::Members => members(&mut part, &look, area),
         Panel::Chat => chat(&mut part, &look, area),
         Panel::Friends => friends(&mut part, &look, area),
      };
      if matches!(panel, Panel::Chat | Panel::Friends) {
         // The night over it all, so the words stay readable.
         let mut veil = gpui::div_any(gpui::layer(0.0, Some(color_of(look.ink.base, 1.0 - look.visible)))?)?;
         gpui::push_any(&mut part, &mut veil);
      }
      let mut part = gpui::div_any(part)?;
      gpui::push_any(&mut scene, &mut part);
   }
   let mut scene = gpui::div_any(scene)?;
   let mut whole = gpui::whole()?;
   gpui::push_any(&mut whole, &mut scene);
   // SAFETY: the caller's element, which moves into the box or goes back.
   let mut view = unsafe { ptr::read(out) };
   if !gpui::push_any(&mut whole, &mut view) {
      // SAFETY: it was not moved.
      unsafe { ptr::write(out, view) };
      return None;
   }
   if look.click {
      crate::modal::listen_mouse_down(&mut whole, ptr::dangling_mut(), &PRESS);
   }
   let _ = splashes(&mut whole, &look);
   let _ = loading(&mut whole, &look, window);
   gpui::write_any(whole, out);
   Some(())
}

/// What goes under Settings, which are drawn over the rest and whose surfaces
/// are as clear.
pub fn under_settings() -> Option<RawAnyElement> {
   let look = look()?;
   let color = mana_theme::own_token("background-base-lower").unwrap_or(look.ink.base);
   let color = look.strength.map_or(color, |strength| inked(color, &look.ink, strength));
   gpui::div_any(gpui::layer(0.0, Some(color_of(color, 1.0)))?)
}

fn server_list(scene: &mut RawDiv, look: &Look, window: (f32, f32)) -> Option<()> {
   let wide = crate::sidebar::rail_width();
   // The account panel reaches over the end of the server list.
   let end = panels()
      .into_iter()
      .find(|(panel, _)| matches!(panel, Panel::Account))
      .map_or(window.1 - 104.0, |(_, [_, top, ..])| top - 6.0);
   let mut part = gpui::window_part([0.0, 0.0, wide, window.1], None)?;
   if look.splats {
      splat(&mut part, 5, look.ink.a, 0.35, [(wide - 150.0) / 2.0, window.1 - 110.0], 150.0)?;
   }
   if look.heads
      && let Some(head) = picture("headLeft", look.minutes)
   {
      let size = look.head.min(64.0).min(wide);
      let high = size / head.aspect;
      show(&mut part, &head, [(wide - size) / 2.0, end - high, size, high])?;
   }
   let mut part = gpui::div_any(part)?;
   gpui::push_any(scene, &mut part);
   Some(())
}

fn channels(part: &mut RawDiv, look: &Look, [_, _, wide, high]: Area) -> Option<()> {
   if look.splats {
      splat(part, 41, look.ink.a, 0.2, [-60.0, high - 220.0], 180.0)?;
      splat(part, 37, look.ink.b, 0.22, [wide - 150.0, (high - 220.0) * 0.4], 220.0)?;
   }
   Some(())
}

fn members(part: &mut RawDiv, look: &Look, [_, _, wide, high]: Area) -> Option<()> {
   if look.splats {
      splat(part, 59, look.ink.a, 0.22, [-70.0, (high - 190.0) * 0.3], 190.0)?;
      splat(part, 53, look.ink.b, 0.28, [wide - 190.0, high - 210.0], 240.0)?;
   }
   if look.heads
      && let Some(head) = picture("headRight", look.minutes)
   {
      let width = look.head * head.aspect;
      show(part, &head, [wide - 8.0 - width, high - 36.0 - look.head, width, look.head])?;
   }
   Some(())
}

fn chat(part: &mut RawDiv, look: &Look, [_, _, wide, high]: Area) -> Option<()> {
   if look.splats {
      splat(part, 23, look.ink.a, 0.5, [(wide - 260.0) * 0.38, high - 290.0], 260.0)?;
      splat(part, 11, look.ink.b, 0.55, [wide - 240.0, -50.0], 300.0)?;
   }
   if !look.chat {
      return Some(());
   }
   let tall = (high * look.size).round();
   let top = high - 64.0 - tall;
   let right = picture("right", look.minutes);
   let left = picture("left", look.minutes);
   if let Some(left) = &left {
      let width = tall * left.aspect;
      let beside = right.as_ref().map_or(0.0, |right| tall * right.aspect * 0.78);
      let at = if look.sides { 6.0 } else { wide - 10.0 - beside - width };
      show(part, left, [at, top, width, tall])?;
   }
   if let Some(right) = &right {
      let width = tall * right.aspect;
      let edge = if look.sides { 6.0 } else { 10.0 };
      show(part, right, [wide - edge - width, top, width, tall])?;
   }
   Some(())
}

fn friends(part: &mut RawDiv, look: &Look, [_, _, wide, high]: Area) -> Option<()> {
   if look.friends
      && let Some(both) = picture("together", look.minutes)
   {
      let tall = (high * 0.52).round();
      let width = tall * both.aspect;
      show(part, &both, [wide - 20.0 - width, high - 10.0 - tall, width, tall])?;
   }
   Some(())
}

// ---------------------------------------------------------------------------
// Splashes.

struct Splash {
   at:      [f32; 2],
   size:    f32,
   seconds: f32,
   second:  bool,
   seed:    u32,
   started: Instant,
}

static SPLASHES: Mutex<Vec<Splash>> = Mutex::new(Vec::new());
static COUNT: AtomicU64 = AtomicU64::new(0);

static PRESS: gpui::RcFnVtbl = gpui::RcFnVtbl::zst(press as *const std::ffi::c_void);

/// Sees every press on Discord before what is pressed does, and lets it go on.
unsafe fn press(
   _data: *const u8,
   event: *const std::ffi::c_void,
   phase: u8,
   _hitbox: *const std::ffi::c_void,
   _window: *const std::ffi::c_void,
   _app: *mut u8,
) {
   let _ = std::panic::catch_unwind(|| {
      if phase != crate::modal::PHASE_CAPTURE || event.is_null() {
         return;
      }
      // SAFETY: GPUI passes the live `&MouseDownEvent`, whose position is first.
      let at = unsafe { event.cast::<[f32; 2]>().read_unaligned() };
      add_splash(at, [44.0, 16.0], 0.55, 0.0);
   });
}

/// A splash at `at`, `size` wide and up to as much more, `late` seconds from
/// now.
fn add_splash(at: [f32; 2], [size, more]: [f32; 2], seconds: f32, late: f32) {
   let count = COUNT.fetch_add(1, Ordering::Relaxed);
   #[expect(clippy::cast_possible_truncation, reason = "a seed")]
   let mut random = Seeded((gpui::now_ms() as u32) ^ (count as u32).wrapping_mul(7919));
   let size = size + more * random.small();
   let seed = 100 + u32::from(byte(random.small() * 7.0));
   let mut all = SPLASHES.lock().unwrap_or_else(PoisonError::into_inner);
   if all.len() > 24 {
      return;
   }
   all.push(Splash {
      at,
      size,
      seconds,
      second: count % 2 == 1,
      seed,
      started: Instant::now() + Duration::from_secs_f32(late),
   });
   if all.len() > 1 {
      return;
   }
   drop(all);
   let _ = std::thread::Builder::new().name("o2cord-ink".to_owned()).spawn(|| {
      loop {
         crate::modal::force_redraw();
         std::thread::sleep(Duration::from_millis(24));
         let mut all = SPLASHES.lock().unwrap_or_else(PoisonError::into_inner);
         all.retain(|one| one.started.elapsed().as_secs_f32() < one.seconds);
         if all.is_empty() {
            break;
         }
      }
      crate::modal::force_redraw();
   });
}

/// A message goes out: a burst of ink over the message box.
pub fn sent() {
   if !look().is_some_and(|look| look.send) {
      return;
   }
   let Some((_, area)) =
      panels().into_iter().find(|(panel, _)| matches!(panel, Panel::Chat | Panel::Friends))
   else {
      return;
   };
   #[expect(clippy::cast_possible_truncation, reason = "a seed")]
   let mut random = Seeded(gpui::now_ms() as u32);
   for index in 0..5_u8 {
      let at = [
         area[0] + area[2] * (0.08 + 0.84 * random.small()),
         area[1] + area[3] - 22.0 - 26.0 * random.small(),
      ];
      add_splash(at, [70.0, 60.0], 0.9, 0.04 * f32::from(index));
   }
}

fn splashes(whole: &mut RawDiv, look: &Look) -> Option<()> {
   let all = SPLASHES.lock().unwrap_or_else(PoisonError::into_inner);
   for one in &*all {
      let part = one.started.elapsed().as_secs_f32() / one.seconds;
      if one.started > Instant::now() || part >= 1.0 {
         continue;
      }
      // It pops up fast, stays, and fades while it spreads a little.
      let (scale, alpha) = if part < 0.35 {
         let step = 1.0 - (1.0 - part / 0.35).powi(3);
         (0.25 + 0.75 * step, 0.95 - 0.05 * step)
      } else {
         let step = (part - 0.35) / 0.65;
         (1.0 + 0.08 * step, 0.9 * (1.0 - step))
      };
      // In steps of twelve pixels: each size is a shape of its own to keep.
      let size = ((one.size * scale) / 12.0).round().max(1.0) * 12.0;
      let color = if one.second { look.ink.b } else { look.ink.a };
      splat(whole, one.seed, color, alpha * 0.95, one.at.map(|at| at - size / 2.0), size)?;
   }
   Some(())
}

// ---------------------------------------------------------------------------
// The loading screen, shown once when Discord starts.

const LOADING: f32 = 2.6;
static LOADED: Mutex<Option<Instant>> = Mutex::new(None);

/// Plays the loading screen now.
pub fn preview() -> Result<(), &'static str> {
   if look().is_none() {
      return Err("Turn SplatInk on first, then preview");
   }
   *LOADED.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
   let _ = std::thread::Builder::new().name("o2cord-ink-loading".to_owned()).spawn(|| {
      loop {
         std::thread::sleep(Duration::from_millis(50));
         crate::modal::force_redraw();
         let mut since = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
         if since.is_none_or(|since| since.elapsed().as_secs_f32() > LOADING) {
            *since = None;
            break;
         }
      }
      crate::modal::force_redraw();
   });
   Ok(())
}

fn loading(whole: &mut RawDiv, look: &Look, (wide, high): (f32, f32)) -> Option<()> {
   static FIRST: Once = Once::new();
   FIRST.call_once(|| {
      if look.loading || look.logo {
         let _ = preview();
      }
   });
   let since = (*LOADED.lock().unwrap_or_else(PoisonError::into_inner))?.elapsed().as_secs_f32();
   if since > LOADING {
      return None;
   }
   let mut screen = gpui::window_part([0.0, 0.0, wide, high], Some(color_of(look.ink.base, 1.0)))?;
   // It fades at the end.
   let shown = ((LOADING - since) / 0.35).clamp(0.0, 1.0);
   gpui::style_div(&mut screen, |s| s.float(s.at.opacity, shown));
   let least = wide.min(high);
   splat(&mut screen, 83, look.ink.a, 0.5, [(wide - least * 0.3) * 0.52, (high - least * 0.3) * 1.35], least * 0.3)?;
   splat(&mut screen, 79, look.ink.b, 0.95, [(wide - least * 0.38) + wide * 0.06, (high - least * 0.38) * 0.18], least * 0.38)?;
   splat(&mut screen, 71, look.ink.a, 0.95, [-0.08 * wide, -0.12 * high], least * 0.46)?;
   let middle = picture("loading", look.minutes);
   if look.loading {
      if let Some(middle) = &middle {
         let tall = high * 0.46;
         let width = tall * middle.aspect;
         show(&mut screen, middle, [(wide - width) / 2.0, (high - tall) * 0.09, width, tall])?;
      } else {
         let tall = high * 0.62;
         if let Some(left) = picture("left", look.minutes) {
            show(&mut screen, &left, [wide * 0.03, high - tall, tall * left.aspect, tall])?;
         }
         if let Some(right) = picture("right", look.minutes) {
            let width = tall * right.aspect;
            show(&mut screen, &right, [wide * 0.97 - width, high - tall, width, tall])?;
         }
      }
   }
   if look.logo {
      const SIZE: f32 = 120.0;
      #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a small number")]
      let turn = (since / 2.4 * TURNS as f32) as u32 % TURNS;
      let middle = if look.loading && middle.is_some() { 0.67 } else { 0.5 };
      for (layer, color, alpha) in [("b", look.ink.b, 1.0), ("a", look.ink.a, 1.0), ("shine", hex(0x00FF_FFFF), 0.85)] {
         let path = gpui::intern_str(&format!("{PREFIX}logo/{layer}-{turn}.svg"));
         let shape = gpui::svg_any(path, gpui::gpui_px(SIZE), color_of(color, alpha))?;
         put(&mut screen, (wide - SIZE) / 2.0, high * middle - SIZE / 2.0, shape)?;
      }
   }
   let mut screen = gpui::div_any(screen)?;
   gpui::push_any(whole, &mut screen);
   Some(())
}

#[cfg(test)]
mod tests {
   use super::*;

   /// From `splat.ts` and `index.ts`, run in Node.
   #[test]
   fn the_same_numbers_as_the_original() {
      for (from, to) in [
         (0x001A_1A1E, 0x001D_1635),
         (0x0012_1214, 0x0017_112A),
         (0x0000_0000, 0x0009_0613),
         (0x00DF_E0E2, 0x00DE_DCE6),
         (0x0094_959C, 0x008E_86AA),
         (0x0058_65F2, 0x00F3_3FA3),
         (0x0000_A8FC, 0x009E_D60E),
         (0x0023_A55A, 0x0023_A55A),
         (0x003C_45A5, 0x00D1_0D7A),
         (0x009B_A8FF, 0x00F7_7BC0),
      ] {
         let (got, want) = (inked(hex(from), &SISTERS, 0.75), hex(to));
         let near = |a: u8, b: u8| a.abs_diff(b) <= 1;
         assert!(
            near(got.r, want.r) && near(got.g, want.g) && near(got.b, want.b),
            "{from:06x}: {got:?} {want:?}"
         );
      }
      let splat = splat_svg(11);
      assert!(splat.contains("C143.6,109.6 144.7,118.6 142.5,123.2C140.3,127.7 135.3,128.4 130.4,131.3"), "{splat}");
      assert!(splat.contains("<circle cx=\"76.1\" cy=\"172.8\" r=\"4.4\"/><rect x=\"110.8\""), "{splat}");
   }
}
