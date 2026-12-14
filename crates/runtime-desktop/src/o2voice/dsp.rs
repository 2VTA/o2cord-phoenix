//! O2 Voice's voices, the same as o2cord's (o2Voice/worklet.ts and voices.ts): one changer takes a
//! voice sample by sample. The nodes are the browser's, whose formulas these follow.

use std::f32::consts::{
   PI,
   TAU,
};

/// What the window's sliders say.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Choice {
   pub on:               bool,
   pub voice:            String,
   /// Percent, 0 to 200.
   pub volume:           f32,
   pub reverse_chunk_ms: f32,
   pub custom_pitch:     f32,
   pub custom_echo:      f32,
   pub custom_reverb:    f32,
   pub custom_grit:      f32,
   pub custom_robot:     f32,
   pub loud_boost:       f32,
   pub loud_bass:        f32,
   pub loud_treble:      f32,
   pub loud_grit:        f32,
}

impl Default for Choice {
   fn default() -> Self {
      Self {
         on:               false,
         voice:            "normal".to_owned(),
         volume:           100.0,
         reverse_chunk_ms: 450.0,
         custom_pitch:     100.0,
         custom_echo:      0.0,
         custom_reverb:    0.0,
         custom_grit:      0.0,
         custom_robot:     0.0,
         loud_boost:       9.0,
         loud_bass:        10.0,
         loud_treble:      0.0,
         loud_grit:        100.0,
      }
   }
}

/// Enough for sounds that only have to be noise.
#[derive(Clone)]
struct Noise(u32);

impl Noise {
   /// 0 to 1.
   fn unit(&mut self) -> f32 {
      self.0 ^= self.0 << 13;
      self.0 ^= self.0 >> 17;
      self.0 ^= self.0 << 5;
      (self.0 >> 8) as f32 / 16_777_216.0
   }

   fn wave(&mut self) -> f32 {
      self.unit().mul_add(2.0, -1.0)
   }
}

// ---------------------------------------------------------------- the worklet

/// Two read heads moving through a short delay line at `ratio` speed, cross-faded so the jumps
/// where a head wraps can't be heard.
struct Pitch {
   ratio: f32,
   span:  usize,
   line:  Vec<f32>,
   at:    usize,
   phase: f32,
}

impl Pitch {
   fn new(rate: f32, ratio: f32) -> Self {
      let span = (rate * 0.045).round() as usize;
      Self { ratio, span, line: vec![0.0; span * 2 + 4], at: 0, phase: 0.0 }
   }

   fn read(&self, behind: f32) -> f32 {
      let size = self.line.len() as f32;
      let at = (self.at as f32 - behind - 1.0).rem_euclid(size);
      let first = at as usize % self.line.len();
      let (a, b) = (self.line[first], self.line[(first + 1) % self.line.len()]);
      (b - a).mul_add(at.fract(), a)
   }

   fn run(&mut self, x: f32) -> f32 {
      self.line[self.at] = x;
      let mut y = x;
      if (self.ratio - 1.0).abs() > f32::EPSILON {
         let span = self.span as f32;
         self.phase = (self.phase + (1.0 - self.ratio) / span).rem_euclid(1.0);
         let other = (self.phase + 0.5).fract();
         y = self.read(self.phase * span) * (PI * self.phase).sin().powi(2)
            + self.read(other * span) * (PI * other).sin().powi(2);
      }
      self.at = (self.at + 1) % self.line.len();
      y
   }
}

/// Fades both ends of a reversed piece, so the cuts don't click.
fn edge(at: usize, length: usize, fade: usize) -> f32 {
   (at.min(length - at) as f32 / fade as f32).min(1.0)
}

/// The voice in pieces, each played backwards one piece late; `babble` makes the pieces short and
/// random, so the rhythm stays and no word does.
struct Reverse {
   babble: bool,
   rate:   f32,
   fade:   usize,
   chunk:  usize,
   heard:  Vec<f32>,
   out:    Vec<f32>,
   at:     usize,
}

impl Reverse {
   fn new(rate: f32, chunk_ms: f32, babble: bool) -> Self {
      let fade = (rate * 0.006).round() as usize;
      let chunk = ((rate * chunk_ms / 1000.0).round() as usize).clamp(fade * 4, rate as usize * 2);
      Self { babble, rate, fade, chunk, heard: Vec::with_capacity(chunk), out: Vec::new(), at: 0 }
   }

   /// The sample, and the next piece's pitch when one begins.
   fn run(&mut self, x: f32, noise: &mut Noise) -> (f32, Option<f32>) {
      self.heard.push(x);
      let mut pitch = None;
      if self.heard.len() >= self.chunk {
         if !self.babble || noise.unit() < 0.6 {
            self.heard.reverse();
         }
         std::mem::swap(&mut self.heard, &mut self.out);
         self.heard.clear();
         self.at = 0;
         if self.babble {
            self.chunk = (self.rate * noise.unit().mul_add(0.05, 0.06)).round() as usize;
            pitch = Some(noise.unit().mul_add(0.18, 0.92));
         }
      }
      let y = self.out.get(self.at).map_or(0.0, |y| y * edge(self.at, self.out.len(), self.fade));
      self.at += 1;
      (y, pitch)
   }
}

// ---------------------------------------------------------------- the browser's nodes

#[derive(Clone, Copy)]
enum Kind {
   Low,
   High,
   Band,
   Peak,
   LowShelf,
   HighShelf,
}

struct Filter {
   /// b0, b1, b2, a1, a2 over a0.
   by:   [f32; 5],
   past: [f32; 4],
}

impl Filter {
   fn new(rate: f32, kind: Kind, frequency: f32, q: f32, gain: f32) -> Self {
      let mut filter = Self { by: [0.0; 5], past: [0.0; 4] };
      filter.tune(rate, kind, frequency, q, gain);
      filter
   }

   /// The formulas of the Web Audio API: a low or high pass takes its `q` in decibels.
   fn tune(&mut self, rate: f32, kind: Kind, frequency: f32, q: f32, gain: f32) {
      let (sin, cos) = (TAU * (frequency / rate).clamp(0.0001, 0.499)).sin_cos();
      let a = 10_f32.powf(gain / 40.0);
      let alpha = match kind {
         Kind::Low | Kind::High => sin / (2.0 * 10_f32.powf(q / 20.0)),
         Kind::Band | Kind::Peak => sin / (2.0 * q),
         Kind::LowShelf | Kind::HighShelf => sin / 2.0 * 2_f32.sqrt(),
      };
      let root = 2.0 * a.sqrt() * alpha;
      let (up, down) = (a + 1.0, a - 1.0);
      let (b, d) = match kind {
         Kind::Low => {
            ([(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
         },
         Kind::High => {
            ([(1.0 + cos) / 2.0, -1.0 - cos, (1.0 + cos) / 2.0], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
         },
         Kind::Band => ([alpha, 0.0, -alpha], [1.0 + alpha, -2.0 * cos, 1.0 - alpha]),
         Kind::Peak => (
            [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
         ),
         Kind::LowShelf => (
            [a * (up - down * cos + root), 2.0 * a * (down - up * cos), a * (up - down * cos - root)],
            [up + down * cos + root, -2.0 * (down + up * cos), up + down * cos - root],
         ),
         Kind::HighShelf => (
            [a * (up + down * cos + root), -2.0 * a * (down + up * cos), a * (up + down * cos - root)],
            [up - down * cos + root, 2.0 * (down - up * cos), up - down * cos - root],
         ),
      };
      self.by = [b[0] / d[0], b[1] / d[0], b[2] / d[0], d[1] / d[0], d[2] / d[0]];
   }

   fn run(&mut self, x: f32) -> f32 {
      let [b0, b1, b2, a1, a2] = self.by;
      let [x1, x2, y1, y2] = self.past;
      let y = b0 * x + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
      // a tail too quiet to hear would slow the processor down
      let y = if y.abs() < 1e-20 { 0.0 } else { y };
      self.past = [x, x1, y, y1];
      y
   }
}

struct Delay {
   line:     Vec<f32>,
   at:       usize,
   feedback: f32,
}

impl Delay {
   fn new(rate: f32, longest: f32, feedback: f32) -> Self {
      Self { line: vec![0.0; (rate * longest) as usize + 4], at: 0, feedback }
   }

   /// What went in `behind` samples ago, part of which goes in again.
   fn run(&mut self, x: f32, behind: f32) -> f32 {
      let size = self.line.len();
      let from = (self.at as f32 - behind.clamp(1.0, size as f32 - 3.0)).rem_euclid(size as f32);
      let first = from as usize % size;
      let (a, b) = (self.line[first], self.line[(first + 1) % size]);
      let y = (b - a).mul_add(from.fract(), a);
      self.line[self.at] = y.mul_add(self.feedback, x);
      self.at = (self.at + 1) % size;
      y
   }
}

/// A sine, from 0.
struct Wave {
   phase: f32,
   step:  f32,
}

impl Wave {
   fn new(rate: f32, frequency: f32) -> Self {
      Self { phase: 0.0, step: frequency / rate }
   }

   fn next(&mut self) -> f32 {
      self.phase = (self.phase + self.step).fract();
      (TAU * self.phase).sin()
   }
}

/// Soft clipping, `amount` 0 to 1.
struct Shaper(f32);

impl Shaper {
   fn new(amount: f32) -> Self {
      Self(amount.mul_add(60.0, 1.0))
   }

   fn run(&self, x: f32) -> f32 {
      (self.0 * x.clamp(-1.0, 1.0)).tanh() / self.0.tanh()
   }
}

/// In place, `size` a power of two.
fn fourier(re: &mut [f32], im: &mut [f32], back: bool) {
   let size = re.len();
   let mut other = 0;
   for at in 1..size {
      let mut bit = size >> 1;
      while other & bit != 0 {
         other ^= bit;
         bit >>= 1;
      }
      other |= bit;
      if at < other {
         re.swap(at, other);
         im.swap(at, other);
      }
   }
   let mut length = 2;
   while length <= size {
      let turn = if back { TAU } else { -TAU } / length as f32;
      for half in 0..length / 2 {
         let (sin, cos) = (turn * half as f32).sin_cos();
         let mut start = half;
         while start < size {
            let pair = start + length / 2;
            let (r, i) = (re[pair] * cos - im[pair] * sin, re[pair] * sin + im[pair] * cos);
            (re[pair], im[pair]) = (re[start] - r, im[start] - i);
            re[start] += r;
            im[start] += i;
            start += length;
         }
      }
      length *= 2;
   }
}

/// Samples worked on at once in a [`Room`], which comes this much late: 5 ms.
const BLOCK: usize = 256;

type Spectrum = (Vec<f32>, Vec<f32>);

/// A made-up room: the voice convolved with fading noise.
struct Room {
   /// The noise, cut into blocks.
   parts:  Vec<Spectrum>,
   /// The latest blocks of the voice, `newest` the last.
   heard:  Vec<Spectrum>,
   newest: usize,
   input:  Vec<f32>,
   output: Vec<f32>,
   tail:   Vec<f32>,
}

impl Room {
   fn new(rate: f32, seconds: f32, decay: f32, noise: &mut Noise) -> Self {
      let length = (rate * seconds).round().max(1.0) as usize;
      let mut sound: Vec<f32> =
         (0..length).map(|at| noise.wave() * (1.0 - at as f32 / length as f32).powf(decay)).collect();
      // the browser levels every room to the same loudness
      let power = (sound.iter().map(|x| x * x).sum::<f32>() / length as f32).sqrt();
      let level = 0.00125 / power.max(0.000_125) * (44_100.0 / rate);
      sound.iter_mut().for_each(|x| *x *= level);
      let parts = sound
         .chunks(BLOCK)
         .map(|part| {
            let (mut re, mut im) = (vec![0.0; BLOCK * 2], vec![0.0; BLOCK * 2]);
            re[..part.len()].copy_from_slice(part);
            fourier(&mut re, &mut im, false);
            (re, im)
         })
         .collect::<Vec<_>>();
      Self {
         heard: vec![(vec![0.0; BLOCK * 2], vec![0.0; BLOCK * 2]); parts.len()],
         parts,
         newest: 0,
         input: Vec::with_capacity(BLOCK),
         output: vec![0.0; BLOCK],
         tail: vec![0.0; BLOCK],
      }
   }

   fn run(&mut self, x: f32) -> f32 {
      let y = self.output[self.input.len()];
      self.input.push(x);
      if self.input.len() == BLOCK {
         self.work();
         self.input.clear();
      }
      y
   }

   fn work(&mut self) {
      self.newest = (self.newest + 1) % self.heard.len();
      let (re, im) = &mut self.heard[self.newest];
      re[..BLOCK].copy_from_slice(&self.input);
      re[BLOCK..].fill(0.0);
      im.fill(0.0);
      fourier(re, im, false);

      let (mut re, mut im) = (vec![0.0; BLOCK * 2], vec![0.0; BLOCK * 2]);
      for (age, (part_re, part_im)) in self.parts.iter().enumerate() {
         let (heard_re, heard_im) =
            &self.heard[(self.newest + self.heard.len() - age) % self.heard.len()];
         // both are real sounds: the second half mirrors the first
         for at in 0..=BLOCK {
            re[at] += part_re[at] * heard_re[at] - part_im[at] * heard_im[at];
            im[at] += part_re[at] * heard_im[at] + part_im[at] * heard_re[at];
         }
      }
      for at in 1..BLOCK {
         re[BLOCK * 2 - at] = re[at];
         im[BLOCK * 2 - at] = -im[at];
      }
      fourier(&mut re, &mut im, true);
      let level = 1.0 / (BLOCK * 2) as f32;
      for at in 0..BLOCK {
         self.output[at] = re[at].mul_add(level, self.tail[at]);
         self.tail[at] = re[BLOCK + at] * level;
      }
   }
}

// ---------------------------------------------------------------- the voices

type Node = Box<dyn FnMut(f32) -> f32 + Send>;

fn ring(rate: f32, mix: f32) -> Node {
   let mut sine = Wave::new(rate, 48.0);
   Box::new(move |x| x * (1.0 - mix) + x * sine.next() * mix * 1.6)
}

fn echo(rate: f32, time: f32, feedback: f32, wet: f32) -> Node {
   let mut delay = Delay::new(rate, time + 0.01, feedback);
   Box::new(move |x| x + delay.run(x, time * rate) * wet)
}

fn reverb(rate: f32, seconds: f32, decay: f32, wet: f32, noise: &mut Noise) -> Node {
   let mut room = Room::new(rate, seconds, decay, noise);
   Box::new(move |x| x * (1.0 - wet * 0.5) + room.run(x) * wet)
}

fn filter(rate: f32, kind: Kind, frequency: f32, q: f32, gain: f32) -> Node {
   let mut filter = Filter::new(rate, kind, frequency, q, gain);
   Box::new(move |x| filter.run(x))
}

fn shaper(amount: f32) -> Node {
   let shaper = Shaper::new(amount);
   Box::new(move |x| shaper.run(x))
}

fn level(by: f32) -> Node {
   Box::new(move |x| x * by)
}

/// `middle`, `depth` and the delay in seconds.
fn wobble(rate: f32, frequency: f32, middle: f32, depth: f32, feedback: f32) -> Node {
   let mut sine = Wave::new(rate, frequency);
   let mut delay = Delay::new(rate, 0.05, feedback);
   Box::new(move |x| delay.run(x, sine.next().mul_add(depth, middle) * rate))
}

/// The voice's words on a hum of one note, like a machine that only knows how
/// to say them: how loud each band of the voice is, put on the same band of a
/// buzz at `note` hertz.
fn machine(rate: f32, note: f32, mix: f32, noise: &Noise) -> Node {
   const BANDS: usize = 14;
   let mut bands: Vec<(Filter, Filter, f32)> = (0..BANDS)
      .map(|at| {
         let frequency = 220.0 * (7200.0_f32 / 220.0).powf(at as f32 / (BANDS - 1) as f32);
         let band = || Filter::new(rate, Kind::Band, frequency, 4.2, 0.0);
         (band(), band(), 0.0)
      })
      .collect();
   let (mut phase, step) = (0.0_f32, note / rate);
   let mut breath = noise.clone();
   // Up quickly, down slower, so no word runs into the next.
   let (up, down) = (1.0 - (-1.0 / (0.004 * rate)).exp(), 1.0 - (-1.0 / (0.022 * rate)).exp());
   Box::new(move |x| {
      phase = (phase + step).fract();
      let hum = phase.mul_add(2.0, -1.0) + breath.wave() * 0.18;
      let mut y = 0.0;
      for (voice, buzz, loud) in &mut bands {
         let now = voice.run(x).abs();
         *loud += (now - *loud) * if now > *loud { up } else { down };
         y += buzz.run(hum) * *loud;
      }
      x.mul_add(1.0 - mix, y * 9.0 * mix)
   })
}

/// Now and then a piece of a word sticks and is said again a few times, and
/// some of those times lower.
fn glitch(rate: f32, noise: &Noise) -> Node {
   let mut random = noise.clone();
   let mut line = vec![0.0_f32; (rate * 0.12) as usize];
   let (mut at, mut loud) = (0, 0.0_f32);
   // What is left of it, the piece's length, how fast it plays, and the place in it.
   let (mut left, mut piece, mut speed, mut place) = (0_usize, 1_usize, 1.0_f32, 0.0_f32);
   let mut wait = (rate * 2.0) as usize;
   let fade = (rate * 0.003) as usize;
   Box::new(move |x| {
      let size = line.len();
      if left > 0 {
         left -= 1;
         let here = place as usize % piece;
         place += speed;
         // `at` stays where it was: the piece is what came just before it.
         return line[(at + size - piece + here) % size] * edge(here, piece, fade);
      }
      line[at] = x;
      at = (at + 1) % size;
      loud += (x.abs() - loud) * 0.002;
      wait = wait.saturating_sub(1);
      // Only while something is said.
      if wait == 0 && loud > 0.012 {
         piece = (rate * random.unit().mul_add(0.045, 0.035)) as usize;
         speed = if random.unit() < 0.35 { 0.7 } else { 1.0 };
         left = piece * (2 + (random.unit() * 3.0) as usize);
         place = 0.0;
         wait = (rate * random.unit().mul_add(2.6, 1.4)) as usize;
      }
      x
   })
}

/// The voice's pitch, and what it goes through after the worklet.
fn voice(rate: f32, choice: &Choice, noise: &mut Noise) -> (f32, Vec<Node>) {
   let share = |percent: f32| percent.clamp(0.0, 100.0) / 100.0;
   match choice.voice.as_str() {
      "chipmunk" => (1.65, vec![filter(rate, Kind::High, 180.0, 0.7, 0.0)]),
      "demon" => {
         (0.62, vec![filter(rate, Kind::LowShelf, 220.0, 0.7, 6.0), shaper(0.12), level(0.85)])
      },
      "robot" => {
         let mut comb = Delay::new(rate, 0.05, 0.45);
         (1.0, vec![ring(rate, 0.85), Box::new(move |x| x + comb.run(x, 0.006 * rate) * 0.5)])
      },
      "radio" => {
         let mut hiss = noise.clone();
         let mut band = Filter::new(rate, Kind::Band, 2400.0, 0.8, 0.0);
         (1.0, vec![
            filter(rate, Kind::High, 450.0, 0.7, 0.0),
            filter(rate, Kind::Low, 3000.0, 0.7, 0.0),
            shaper(0.35),
            level(0.8),
            Box::new(move |x| x + band.run(hiss.wave()) * 0.012),
         ])
      },
      "phone" => (1.0, vec![
         filter(rate, Kind::High, 500.0, 0.7, 0.0),
         filter(rate, Kind::Low, 3200.0, 0.7, 0.0),
         filter(rate, Kind::Peak, 1700.0, 1.0, 5.0),
         shaper(0.1),
      ]),
      "alien" => (1.22, vec![wobble(rate, 7.0, 0.008, 0.003, 0.35)]),
      "underwater" => {
         let mut sine = Wave::new(rate, 0.9);
         let mut low = Filter::new(rate, Kind::Low, 650.0, 2.0, 0.0);
         let mut count = 0_u32;
         (0.94, vec![Box::new(move |x| {
            let frequency = sine.next().mul_add(260.0, 650.0);
            if count.is_multiple_of(32) {
               low.tune(rate, Kind::Low, frequency, 2.0, 0.0);
            }
            count = count.wrapping_add(1);
            low.run(x) * 1.3
         })])
      },
      "cave" => (1.0, vec![reverb(rate, 3.2, 2.2, 0.55, noise)]),
      "ghost" => (0.96, vec![
         filter(rate, Kind::High, 350.0, 0.7, 0.0),
         level(0.9),
         echo(rate, 0.32, 0.38, 0.45),
         reverb(rate, 4.0, 1.6, 0.6, noise),
      ]),
      "megaphone" => (1.0, vec![
         filter(rate, Kind::High, 650.0, 0.7, 0.0),
         filter(rate, Kind::Low, 4200.0, 0.7, 0.0),
         shaper(0.55),
         level(0.6),
      ]),
      "loud" => {
         let mut nodes = vec![
            level(choice.loud_boost.clamp(1.0, 20.0)),
            filter(rate, Kind::LowShelf, 180.0, 0.7, choice.loud_bass.clamp(0.0, 20.0)),
            filter(rate, Kind::HighShelf, 3500.0, 0.7, choice.loud_treble.clamp(0.0, 15.0)),
         ];
         if choice.loud_grit > 0.0 {
            nodes.push(shaper(share(choice.loud_grit)));
         }
         nodes.push(level(0.98));
         (1.0, nodes)
      },
      "squid" => (1.75, vec![
         wobble(rate, 9.0, 0.004, 0.0015, 0.0),
         filter(rate, Kind::High, 220.0, 0.7, 0.0),
         filter(rate, Kind::HighShelf, 3000.0, 0.7, 5.0),
      ]),
      // After Cyn of Murder Drones: a small girl's voice out of a machine.
      "cyn" => {
         let mut comb = Delay::new(rate, 0.05, 0.4);
         (1.24, vec![
            filter(rate, Kind::High, 190.0, 0.7, 0.0),
            glitch(rate, noise),
            machine(rate, 262.0, 0.5, noise),
            Box::new(move |x| x + comb.run(x, 0.0043 * rate) * 0.35),
            filter(rate, Kind::Peak, 2700.0, 1.0, 4.0),
            filter(rate, Kind::HighShelf, 6500.0, 0.7, -4.0),
            shaper(0.02),
            level(0.9),
         ])
      },
      "custom" => {
         let mut nodes = Vec::new();
         let (grit, robot) = (share(choice.custom_grit), share(choice.custom_robot));
         let (again, room) = (share(choice.custom_echo), share(choice.custom_reverb));
         if grit > 0.0 {
            nodes.extend([shaper(grit * 0.6), level(1.0 - grit / 3.0)]);
         }
         if robot > 0.0 {
            nodes.push(ring(rate, robot * 0.85));
         }
         if again > 0.0 {
            nodes.push(echo(rate, 0.28, again * 0.55, again * 0.6));
         }
         if room > 0.0 {
            nodes.push(reverb(rate, 2.6, 2.0, room * 0.7, noise));
         }
         (choice.custom_pitch.clamp(50.0, 200.0) / 100.0, nodes)
      },
      _ => (1.0, Vec::new()),
   }
}

/// One microphone's voice being changed.
pub struct Changer {
   rate:       f32,
   noise:      Noise,
   pitch:      Pitch,
   ratio:      f32,
   reverse:    Option<Reverse>,
   nodes:      Vec<Node>,
   volume:     f32,
   /// A sentence said while recording, then what is left of it to play backwards.
   clip:       Vec<f32>,
   clip_said:  usize,
   recording:  bool,
}

/// The longest sentence.
const CLIP_SECONDS: usize = 20;

impl Changer {
   pub fn new(rate: u32, choice: &Choice) -> Self {
      let rate = rate as f32;
      let mut noise = Noise(0x9E37_79B9);
      let (ratio, nodes) = voice(rate, choice, &mut noise);
      let babble = choice.voice == "squid";
      let reverse = (babble || choice.voice == "reverse").then(|| {
         Reverse::new(rate, if babble { 80.0 } else { choice.reverse_chunk_ms }, babble)
      });
      Self {
         rate,
         pitch: Pitch::new(rate, ratio),
         noise,
         ratio,
         reverse,
         nodes,
         volume: choice.volume.clamp(0.0, 200.0) / 100.0,
         clip: Vec::new(),
         clip_said: 0,
         recording: false,
      }
   }

   /// Takes the sentence of the changer this one follows.
   pub fn follow(&mut self, before: &mut Self) {
      self.clip = std::mem::take(&mut before.clip);
      self.clip_said = before.clip_said;
      self.recording = before.recording;
   }

   /// While recording nobody hears anything; after it the sentence plays backwards.
   pub fn record(&mut self, on: bool) {
      if on {
         self.clip.clear();
      }
      self.recording = on;
      self.clip_said = self.clip.len();
   }

   pub fn playing_back(&self) -> bool {
      !self.recording && !self.clip.is_empty()
   }

   pub fn run(&mut self, sound: &mut [f32]) {
      let fade = (self.rate * 0.006) as usize;
      for sample in sound {
         let mut x = self.pitch.run(*sample);
         if let Some(reverse) = &mut self.reverse {
            let (y, pitch) = reverse.run(x, &mut self.noise);
            x = y;
            if let Some(pitch) = pitch {
               self.pitch.ratio = self.ratio * pitch;
            }
         }
         if self.recording {
            if self.clip.len() < self.rate as usize * CLIP_SECONDS {
               self.clip.push(x);
            }
            x = 0.0;
         } else if let Some(said) = self.clip.pop() {
            x = said * edge(self.clip.len(), self.clip_said, fade);
         }
         for node in &mut self.nodes {
            x = node(x);
         }
         *sample = (x * self.volume).clamp(-1.0, 1.0);
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const RATE: u32 = 48_000;
   const VOICES: [&str; 16] = [
      "normal", "chipmunk", "demon", "robot", "radio", "phone", "alien", "underwater", "cave", "ghost",
      "megaphone", "loud", "squid", "reverse", "cyn", "custom",
   ];

   fn tone(frequency: f32, seconds: f32) -> Vec<f32> {
      let mut wave = Wave::new(RATE as f32, frequency);
      (0..(RATE as f32 * seconds) as usize).map(|_| wave.next() * 0.3).collect()
   }

   /// How often the sound goes up through zero in a second.
   fn heard(sound: &[f32]) -> f32 {
      let ups = sound.windows(2).filter(|pair| pair[0] <= 0.0 && pair[1] > 0.0).count();
      ups as f32 * RATE as f32 / sound.len() as f32
   }

   fn loudness(sound: &[f32]) -> f32 {
      (sound.iter().map(|x| x * x).sum::<f32>() / sound.len() as f32).sqrt()
   }

   fn chosen(voice: &str) -> Choice {
      Choice { voice: voice.to_owned(), custom_echo: 50.0, custom_reverb: 50.0, custom_grit: 50.0, custom_robot: 50.0, ..Choice::default() }
   }

   #[test]
   fn every_voice_is_heard_and_stays_in_bounds() {
      let mut plain = tone(220.0, 2.0);
      Changer::new(RATE, &chosen("normal")).run(&mut plain);
      for voice in VOICES {
         let mut sound = tone(220.0, 2.0);
         let started = std::time::Instant::now();
         let mut changer = Changer::new(RATE, &chosen(voice));
         let made = started.elapsed();
         for part in sound.chunks_mut(480) {
            changer.run(part);
         }
         let took = started.elapsed();
         let late = &sound[RATE as usize..];
         println!("{voice:>10}: {:.3} loud, {:.0} Hz, made in {made:?}, 2 s in {took:?}", loudness(late), heard(late));
         assert!(sound.iter().all(|x| x.is_finite() && x.abs() <= 1.0), "{voice}");
         assert!(loudness(late) > 0.02, "{voice} is silent");
         assert!(voice == "normal" || sound != plain, "{voice} changes nothing");
      }
   }

   #[test]
   fn pitch_moves_as_told() {
      for (voice, ratio) in [("chipmunk", 1.65), ("demon", 0.62)] {
         let mut sound = tone(300.0, 2.0);
         Changer::new(RATE, &chosen(voice)).run(&mut sound);
         let got = heard(&sound[RATE as usize..]) / 300.0;
         assert!((got - ratio).abs() < 0.1, "{voice}: {got}");
      }
   }

   #[test]
   fn a_sentence_comes_back_backwards() {
      let mut changer = Changer::new(RATE, &Choice::default());
      changer.record(true);
      let mut sound: Vec<f32> = (0..4800).map(|at| at as f32 / 4800.0).collect();
      changer.run(&mut sound);
      assert!(sound.iter().all(|&x| x == 0.0), "nothing while recording");
      changer.record(false);
      assert!(changer.playing_back());
      let mut sound = vec![0.0; 4800];
      changer.run(&mut sound);
      assert!((sound[2400] - 0.5).abs() < 0.01 && sound[1200] > sound[3600]);
      assert!(!changer.playing_back());
   }

   #[test]
   fn a_room_is_the_slow_sum() {
      let mut room = Room::new(8000.0, 0.2, 2.0, &mut Noise(7));
      let mut again = Noise(7);
      let mut sound: Vec<f32> = (0..1600).map(|at| again.wave() * (1.0 - at as f32 / 1600.0).powf(2.0)).collect();
      let power = (sound.iter().map(|x| x * x).sum::<f32>() / 1600.0).sqrt();
      sound.iter_mut().for_each(|x| *x *= 0.00125 / power * (44_100.0 / 8000.0));
      let input: Vec<f32> = (0..4000).map(|_| again.wave()).collect();
      let output: Vec<f32> = input.iter().map(|&x| room.run(x)).collect();
      for at in [300_usize, 1999, 3500] {
         let slow: f32 = (0..1600).filter_map(|age| Some(sound[age] * input[(at - BLOCK).checked_sub(age)?])).sum();
         assert!((output[at] - slow).abs() < 1e-4, "{at}: {} {slow}", output[at]);
      }
   }
}
