//! o2cord: painting the loading screen's picture. The picture is its letters,
//! drawn each in its own place, and a brush gives them colours. What is not
//! painted stays in the theme's colour.
//!
//! A press on the canvas starts a thread that follows the pointer while the
//! button is held, so dragging paints.

use std::{
   ffi::c_void,
   sync::{
      Mutex,
      PoisonError,
      atomic::{
         AtomicBool,
         Ordering,
      },
   },
   time::Duration,
};

use crate::{
   gpui::{
      self,
      RawDiv,
      RcFnVtbl,
   },
   mana_theme,
};

pub const COLORS: [u32; 8] = [
   0xFF_FFFF, 0xFF_5FB0, 0xB3_6BFF, 0x3D_A5FF, 0x29_E6D6, 0x4D_FF7A, 0xFF_D23D, 0xFF_4D4D,
];
/// How far around the pointer each brush reaches, in character widths.
pub const BRUSHES: [(&str, f32); 4] = [("Fine", 0.0), ("Small", 1.4), ("Medium", 2.8), ("Big", 5.5)];
/// A character no colour was given.
const CLEAR: u8 = u8::MAX;
const UNDO_STEPS: usize = 40;
const FILE: &str = "o2cord-boot-paint.txt";

pub type Paint = Vec<Vec<u8>>;

struct Canvas {
   lines: Vec<Vec<char>>,
   paint: Paint,
   /// Tells the picture the paint was made on from another.
   sum:   u32,
   color: u8,
   brush: usize,
   erase: bool,
   undo:  Vec<Paint>,
   /// A character's box as the canvas was last drawn.
   cell:  (f32, f32),
}

static CANVAS: Mutex<Option<Canvas>> = Mutex::new(None);
static DRAGGING: AtomicBool = AtomicBool::new(false);

fn canvas() -> std::sync::MutexGuard<'static, Option<Canvas>> {
   CANVAS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn split(art: &str) -> Vec<Vec<char>> {
   art.lines()
      .take(80)
      .map(|line| line.trim_end().chars().take(120).collect())
      .collect()
}

fn width(lines: &[Vec<char>]) -> usize {
   lines.iter().map(Vec::len).max().unwrap_or(0).max(1)
}

fn written(sum: u32, paint: &Paint) -> String {
   let mut out = format!("{sum:08x}\n");
   for row in paint {
      out.extend(row.iter().map(|&spot| {
         char::from_digit(u32::from(spot), 10).unwrap_or('.')
      }));
      out.push('\n');
   }
   out
}

/// The paint in `file` for a picture whose sum is `sum`, shaped as `lines`.
fn read(file: &str, sum: u32, lines: &[Vec<char>]) -> Paint {
   let mut rows = file.lines();
   let same = rows.next() == Some(format!("{sum:08x}").as_str());
   let across = width(lines);
   (0..lines.len())
      .map(|_| {
         let mut row: Vec<u8> = rows
            .next()
            .filter(|_| same)
            .unwrap_or_default()
            .chars()
            .map(|spot| spot.to_digit(10).map_or(CLEAR, |spot| spot as u8))
            .collect();
         row.resize(across, CLEAR);
         row
      })
      .collect()
}

fn painted(paint: &Paint) -> bool {
   paint.iter().flatten().any(|&spot| spot != CLEAR)
}

/// The colours painted on `art`, when any were.
pub fn saved(art: &str) -> Option<Paint> {
   let lines = split(art);
   let file = std::fs::read_to_string(crate::looks::themes_dir().join(FILE)).ok()?;
   Some(read(&file, crc32fast::hash(art.as_bytes()), &lines)).filter(painted)
}

/// `line` cut where the colour changes.
pub fn runs(line: &str, paint: &[u8]) -> Vec<(String, Option<u32>)> {
   let mut out: Vec<(String, Option<u32>)> = Vec::new();
   for (at, letter) in line.chars().enumerate() {
      let color = paint.get(at).and_then(|&spot| COLORS.get(usize::from(spot))).copied();
      match out.last_mut() {
         Some((text, last)) if *last == color => text.push(letter),
         _ => out.push((letter.to_string(), color)),
      }
   }
   out
}

/// Takes `art` onto the canvas, with what was painted on it before.
pub fn load(art: &str) {
   let lines = split(art);
   let sum = crc32fast::hash(art.as_bytes());
   let file = std::fs::read_to_string(crate::looks::themes_dir().join(FILE)).unwrap_or_default();
   let paint = read(&file, sum, &lines);
   let mut slot = canvas();
   let (color, brush, cell) = slot.as_ref().map_or((1, 2, (7.0, 13.0)), |old| (old.color, old.brush, old.cell));
   *slot = Some(Canvas { lines, paint, sum, color, brush, erase: false, undo: Vec::new(), cell });
}

/// The brush's colour, size, whether it erases and whether there is something
/// to undo.
pub fn brush() -> (u8, usize, bool, bool) {
   canvas()
      .as_ref()
      .map_or((0, 0, false, false), |c| (c.color, c.brush, c.erase, !c.undo.is_empty()))
}

pub enum Tool {
   Color(u8),
   Brush(usize),
   Eraser,
   Undo,
   Fill,
   Clear,
}

fn remember(canvas: &mut Canvas) {
   canvas.undo.push(canvas.paint.clone());
   if canvas.undo.len() > UNDO_STEPS {
      canvas.undo.remove(0);
   }
}

pub fn choose(tool: &Tool) {
   let mut slot = canvas();
   let Some(canvas) = slot.as_mut() else {
      return;
   };
   match *tool {
      Tool::Color(color) => {
         canvas.color = color;
         canvas.erase = false;
      },
      Tool::Brush(brush) => canvas.brush = brush.min(BRUSHES.len() - 1),
      Tool::Eraser => canvas.erase = !canvas.erase,
      Tool::Undo => {
         if let Some(before) = canvas.undo.pop() {
            canvas.paint = before;
         }
      },
      Tool::Fill | Tool::Clear => {
         remember(canvas);
         let spot = if matches!(tool, Tool::Fill) { canvas.color } else { CLEAR };
         canvas.paint.iter_mut().for_each(|row| row.fill(spot));
      },
   }
   drop(slot);
   if matches!(tool, Tool::Undo | Tool::Fill | Tool::Clear) {
      save();
   }
}

fn save() {
   let Some(text) = canvas().as_ref().map(|c| written(c.sum, &c.paint)) else {
      return;
   };
   if let Err(err) = std::fs::write(crate::looks::themes_dir().join(FILE), text) {
      log::warn!("o2paint: saving: {err}");
   }
}

/// Paints around (`x`, `y`), in the canvas's own pixels. Whether it changed.
fn dab(canvas: &mut Canvas, x: f32, y: f32, spot: u8) -> bool {
   let (cw, ch) = canvas.cell;
   let radius = BRUSHES[canvas.brush].1 * cw;
   let under = ((y / ch).floor(), (x / cw).floor());
   let mut changed = false;
   for (row, spots) in canvas.paint.iter_mut().enumerate() {
      for (col, at) in spots.iter_mut().enumerate() {
         let (dx, dy) = ((col as f32 + 0.5) * cw - x, (row as f32 + 0.5) * ch - y);
         let here = (row as f32, col as f32) == under || dx.hypot(dy) <= radius;
         if here && *at != spot {
            *at = spot;
            changed = true;
         }
      }
   }
   changed
}

/// The canvas, each character in its place, `row` pixels high. With `brush`
/// a press on it paints.
pub fn draw(row: u32, brush: bool) -> Option<RawDiv> {
   let mut slot = canvas();
   let canvas = slot.as_mut()?;
   let ch = row as f32;
   let cw = (ch * 0.55).max(3.0);
   if brush {
      canvas.cell = (cw, ch);
   }
   let token = |name: &str, or: [f32; 4]| {
      mana_theme::read_token(name).map_or(or, |color| mana_theme::color_to_hsla(color, Some(1.0)))
   };
   let back = token("background-base-lowest", [0.0, 0.0, 0.0, 1.0]);
   let plain = token("text-default", [0.0, 0.0, 0.9, 1.0]);
   let (wide, high) = (cw * width(&canvas.lines) as f32, ch * canvas.lines.len() as f32);
   let mut area = gpui::sized_box(wide, high, back)?;
   for (y, line) in canvas.lines.iter().enumerate() {
      for (x, &letter) in line.iter().enumerate() {
         // Blank braille and spaces show nothing.
         if letter == ' ' || letter == '\u{2800}' {
            continue;
         }
         let color = canvas.paint[y]
            .get(x)
            .and_then(|&spot| COLORS.get(usize::from(spot)))
            .map_or(plain, |&color| gpui::argb_to_hsla(0xFF00_0000 | color));
         let text = gpui::line(letter.encode_utf8(&mut [0; 4]), color, ch * 0.85)?;
         let place = gpui::push_div(gpui::placed(x as f32 * cw, y as f32 * ch)?, text);
         area = gpui::push_div(area, place);
      }
   }
   drop(slot);
   if brush {
      gpui::pointing(&mut area);
      crate::modal::listen_mouse_down(&mut area, std::ptr::dangling_mut::<u8>(), &PRESS_VTBL);
   }
   Some(area)
}

static PRESS_VTBL: RcFnVtbl = RcFnVtbl::zst(press as *const c_void);

/// The canvas's place in the window, out of what GPUI hands a press: its box,
/// the point pressed, and how many of the box's units a canvas pixel is.
struct Place {
   left:  f32,
   top:   f32,
   unit:  f32,
   point: (f32, f32),
}

/// Finds the box of a `wide` by `high` canvas in `hitbox`, and the pressed
/// point inside it in `event`. Neither's field order is known, so each is
/// found by what it has to be.
fn place(hitbox: &[f32; 10], event: &[f32; 6], wide: f32, high: f32) -> Option<Place> {
   (2..9).find_map(|at| {
      let (w, h) = (hitbox[at], hitbox[at + 1]);
      let unit = w / wide;
      if !(0.4..=4.0).contains(&unit) || (h / high - unit).abs() > unit * 0.02 {
         return None;
      }
      let (left, top) = (hitbox[at - 2], hitbox[at - 1]);
      let point = event.windows(2).find(|p| {
         p[0] >= left - 1.0 && p[0] <= left + w + 1.0 && p[1] >= top - 1.0 && p[1] <= top + h + 1.0
            // A point, not two small numbers that happen to fit.
            && p[0] > 1.0 && p[1] > 1.0
      })?;
      Some(Place { left, top, unit, point: (point[0], point[1]) })
   })
}

#[cfg(windows)]
mod os {
   #[link(name = "user32")]
   unsafe extern "system" {
      fn GetActiveWindow() -> isize;
      fn GetCursorPos(point: *mut [i32; 2]) -> i32;
      fn ScreenToClient(window: isize, point: *mut [i32; 2]) -> i32;
      fn GetAsyncKeyState(key: i32) -> i16;
   }

   pub fn window() -> isize {
      // SAFETY: takes nothing.
      unsafe { GetActiveWindow() }
   }

   /// The pointer in `window`'s own physical pixels.
   pub fn pointer(window: isize) -> Option<(f32, f32)> {
      let mut point = [0_i32; 2];
      // SAFETY: `point` is this call's own, a `POINT` as two numbers.
      let ok = unsafe {
         GetCursorPos(&raw mut point) != 0 && ScreenToClient(window, &raw mut point) != 0
      };
      ok.then_some((point[0] as f32, point[1] as f32))
   }

   pub fn held(key: i32) -> bool {
      // SAFETY: takes a key number.
      unsafe { GetAsyncKeyState(key) < 0 }
   }
}

#[cfg(not(windows))]
mod os {
   pub fn window() -> isize {
      0
   }

   pub fn pointer(_: isize) -> Option<(f32, f32)> {
      None
   }

   pub fn held(_: i32) -> bool {
      false
   }
}

const LEFT_BUTTON: i32 = 1;
const RIGHT_BUTTON: i32 = 2;

/// Rust ABI like the `Fn::call` slot it fills.
unsafe fn press(
   _data: *const u8,
   event: *const c_void,
   phase: u8,
   hitbox: *const c_void,
   window: *const c_void,
   _app: *mut u8,
) {
   let _ = std::panic::catch_unwind(|| {
      if phase != crate::modal::PHASE_BUBBLE
         || event.is_null()
         || hitbox.is_null()
         || !crate::modal::hovered(hitbox, window)
      {
         return;
      }
      // SAFETY: GPUI passes the live `&Hitbox`, which holds an id, two boxes
      // of four numbers and more, and the live `&MouseDownEvent`, which holds
      // a button, a point, the keys held and a count. Both reads stay inside.
      let (hitbox, event) = unsafe {
         (
            hitbox.cast::<[f32; 10]>().read_unaligned(),
            event.cast::<[f32; 6]>().read_unaligned(),
         )
      };
      start_drag(&hitbox, &event);
   });
}

fn start_drag(hitbox: &[f32; 10], event: &[f32; 6]) {
   let Some((wide, high)) = canvas().as_ref().map(|c| {
      (c.cell.0 * width(&c.lines) as f32, c.cell.1 * c.lines.len() as f32)
   }) else {
      return;
   };
   let Some(at) = place(hitbox, event, wide, high) else {
      log::warn!("o2paint: canvas {wide}x{high} not found in {hitbox:?} / {event:?}");
      phoenix_ui_desktop::toast("Painting doesn't work on this Discord build");
      return;
   };
   let window = os::window();
   let Some(pointer) = os::pointer(window) else {
      return;
   };
   // Physical pixels for each unit of the window.
   let scale = (pointer.0 / at.point.0, pointer.1 / at.point.1);
   let scale = if (scale.0 - scale.1).abs() < 0.05 { scale.0 } else { scale.0.max(scale.1) };
   if !(0.5..=4.0).contains(&scale) || DRAGGING.swap(true, Ordering::AcqRel) {
      return;
   }
   log::info!("o2paint: canvas at {},{} unit {} scale {scale}", at.left, at.top, at.unit);
   let erasing = os::held(RIGHT_BUTTON);
   let button = if erasing { RIGHT_BUTTON } else { LEFT_BUTTON };
   let inside = move |p: (f32, f32)| {
      ((p.0 / scale - at.left) / at.unit, (p.1 / scale - at.top) / at.unit)
   };
   let start = ((at.point.0 - at.left) / at.unit, (at.point.1 - at.top) / at.unit);
   let spawned = std::thread::Builder::new()
      .name("o2cord-paint".to_owned())
      .spawn(move || {
         if let Some(canvas) = canvas().as_mut() {
            remember(canvas);
         }
         let mut last = start;
         let mut now = start;
         loop {
            let changed = canvas().as_mut().is_some_and(|canvas| {
               let spot = if canvas.erase || erasing { CLEAR } else { canvas.color };
               // Fills the gap since the last look, so a fast drag leaves no holes.
               let step = canvas.cell.0 / 2.0;
               let steps = ((now.0 - last.0).hypot(now.1 - last.1) / step).ceil().clamp(1.0, 400.0);
               let mut changed = false;
               for i in 1..=steps as u32 {
                  let t = i as f32 / steps;
                  changed |= dab(canvas, last.0 + (now.0 - last.0) * t, last.1 + (now.1 - last.1) * t, spot);
               }
               changed
            });
            if changed {
               redraw();
            }
            if !os::held(button) {
               break;
            }
            std::thread::sleep(Duration::from_millis(16));
            last = now;
            if let Some(pointer) = os::pointer(window) {
               now = inside(pointer);
            }
         }
         save();
         DRAGGING.store(false, Ordering::Release);
      });
   if spawned.is_err() {
      DRAGGING.store(false, Ordering::Release);
   }
}

fn redraw() {
   crate::modal::refresh_overlays();
   crate::modal::force_redraw();
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn paint_is_kept_only_for_its_own_picture() {
      let lines = split("ab\nc");
      let paint = vec![vec![1, CLEAR], vec![CLEAR, 7]];
      let file = written(5, &paint);
      assert_eq!(read(&file, 5, &lines), paint);
      assert!(!painted(&read(&file, 6, &lines)));
   }

   #[test]
   fn a_line_splits_where_its_colour_changes() {
      let runs = runs("abcd", &[1, 1, CLEAR, 2]);
      assert_eq!(runs, [
         ("ab".to_owned(), Some(COLORS[1])),
         ("c".to_owned(), None),
         ("d".to_owned(), Some(COLORS[2])),
      ]);
   }

   #[test]
   fn a_canvas_is_found_in_either_order() {
      let hitbox = [0.0, 0.0, 100.0, 200.0, 300.0, 400.0, 0.0, 0.0, 900.0, 800.0];
      let event = [0.0, 150.0, 250.0, 0.0, 0.0, 0.0];
      let at = place(&hitbox, &event, 300.0, 400.0).expect("found");
      assert!((at.left - 100.0).abs() < 0.1 && (at.unit - 1.0).abs() < 0.01);
      assert_eq!(at.point, (150.0, 250.0));
      assert!(place(&hitbox, &event, 640.0, 480.0).is_none());
   }

   #[test]
   fn a_dab_paints_around_the_pointer() {
      let mut canvas = Canvas {
         lines: split("aaaaaaaaaa\naaaaaaaaaa"),
         paint: vec![vec![CLEAR; 10]; 2],
         sum:   0,
         color: 1,
         brush: 0,
         erase: false,
         undo:  Vec::new(),
         cell:  (5.0, 10.0),
      };
      assert!(dab(&mut canvas, 12.0, 4.0, 3));
      assert_eq!(canvas.paint[0][2], 3);
      assert_eq!(canvas.paint.iter().flatten().filter(|&&s| s == 3).count(), 1);
   }
}
