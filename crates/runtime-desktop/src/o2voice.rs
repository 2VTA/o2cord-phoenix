//! o2cord: O2 Voice, a voice changer for calls.
//!
//! Phoenix records the microphone in its own process, through Windows' `IAudioCaptureClient`. The
//! classes behind it are Windows' own, so their tables of functions are pointed here: every piece
//! of sound Discord asks for is changed on its way ([`dsp`]). No virtual cable, and nothing in
//! Discord is touched. A recording of what the computer plays, as a shared screen's sound is, is
//! left alone.

mod dsp;

use std::{
   cell::Cell,
   ffi::c_void,
   mem::transmute,
   ptr,
   slice,
   sync::{
      Mutex,
      MutexGuard,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicU64,
         Ordering,
      },
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use dsp::{
   Changer,
   Choice,
};
use windows::{
   Win32::{
      Foundation::S_OK,
      Media::Audio::{
         AUDCLNT_BUFFERFLAGS_SILENT,
         AUDCLNT_SHAREMODE_SHARED,
         AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
         AUDCLNT_STREAMFLAGS_LOOPBACK,
         AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
         EDataFlow,
         IAudioCaptureClient,
         IAudioClient,
         IAudioClient3,
         IAudioRenderClient,
         IMMDeviceEnumerator,
         MMDeviceEnumerator,
         WAVEFORMATEX,
         eCapture,
         eCommunications,
         eRender,
      },
      System::{
         Com::{
            CLSCTX_ALL,
            COINIT_MULTITHREADED,
            CoCreateInstance,
            CoInitializeEx,
            CoTaskMemFree,
         },
         Memory::{
            PAGE_EXECUTE_READWRITE,
            PAGE_PROTECTION_FLAGS,
            PAGE_READWRITE,
            VirtualProtect,
         },
      },
   },
   core::{
      GUID,
      HRESULT,
      Interface,
   },
};

type Initialize =
   unsafe extern "system" fn(*mut c_void, i32, u32, i64, i64, *const u8, *const GUID) -> HRESULT;
type InitializeShared =
   unsafe extern "system" fn(*mut c_void, u32, u32, *const u8, *const GUID) -> HRESULT;
type GetService = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
type GetBuffer = unsafe extern "system" fn(
   *mut c_void,
   *mut *mut u8,
   *mut u32,
   *mut u32,
   *mut u64,
   *mut u64,
) -> HRESULT;

/// Places in `IAudioClient3`'s table, whose beginning is `IAudioClient`'s, and
/// `IAudioCaptureClient`'s.
const INITIALIZE: usize = 3;
const GET_SERVICE: usize = 14;
const INITIALIZE_SHARED: usize = 20;
const GET_BUFFER: usize = 3;

static INITIALIZED: OnceLock<Initialize> = OnceLock::new();
static INITIALIZED_SHARED: OnceLock<InitializeShared> = OnceLock::new();
static SERVICED: OnceLock<GetService> = OnceLock::new();
static BUFFERED: OnceLock<GetBuffer> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Format {
   rate:     u32,
   channels: usize,
   bits:     usize,
   float:    bool,
}

impl Format {
   /// # Safety
   ///
   /// `at` is a `WAVEFORMATEX` with as much after it as it says.
   unsafe fn read(at: *const u8) -> Option<Self> {
      // SAFETY: the structure is packed, 18 bytes.
      let (tag, channels, rate, bits, more) = unsafe {
         (
            at.cast::<u16>().read_unaligned(),
            at.add(2).cast::<u16>().read_unaligned(),
            at.add(4).cast::<u32>().read_unaligned(),
            at.add(14).cast::<u16>().read_unaligned(),
            at.add(16).cast::<u16>().read_unaligned(),
         )
      };
      let kind = if tag == 0xFFFE && more >= 22 {
         // SAFETY: the extension's kind of sound, whose first part is the old tag.
         unsafe { at.add(24).cast::<u32>().read_unaligned() }
      } else {
         u32::from(tag)
      };
      let float = kind == 3;
      ((float && bits == 32) || (kind == 1 && matches!(bits, 16 | 24 | 32)))
         .then_some(())
         .filter(|()| (1..=8).contains(&channels) && (8000..=192_000).contains(&rate))?;
      Some(Self { rate, channels: usize::from(channels), bits: usize::from(bits), float })
   }

   const fn frame(self) -> usize {
      self.channels * self.bits / 8
   }

   fn take(self, bytes: &[u8], sound: &mut Vec<f32>) {
      let width = self.bits / 8;
      sound.clear();
      sound.extend(bytes.chunks_exact(self.frame()).map(|frame| {
         let all: f32 = frame
            .chunks_exact(width)
            .map(|one| match *one {
               [a, b] => f32::from(i16::from_le_bytes([a, b])) / 32768.0,
               [a, b, c] => (i32::from_le_bytes([0, a, b, c]) >> 8) as f32 / 8_388_608.0,
               [a, b, c, d] if self.float => f32::from_le_bytes([a, b, c, d]),
               [a, b, c, d] => i32::from_le_bytes([a, b, c, d]) as f32 / 2_147_483_648.0,
               _ => 0.0,
            })
            .sum();
         all / self.channels as f32
      }));
   }

   fn give(self, sound: &[f32], bytes: &mut Vec<u8>) {
      bytes.clear();
      for &x in sound {
         for _ in 0..self.channels {
            match (self.bits, self.float) {
               (16, _) => bytes.extend(((x * 32767.0) as i16).to_le_bytes()),
               (24, _) => bytes.extend(&((x * 8_388_607.0) as i32).to_le_bytes()[..3]),
               (_, true) => bytes.extend(x.to_le_bytes()),
               (..) => bytes.extend(((f64::from(x) * 2_147_483_647.0) as i32).to_le_bytes()),
            }
         }
      }
   }
}

/// One recording of a microphone.
struct Stream {
   client:  usize,
   capture: usize,
   format:  Format,
   changer: Option<(u64, Changer)>,
   /// The [`RECORDING`] press it has followed.
   pressed: u64,
   sound:   Vec<f32>,
   bytes:   Vec<u8>,
}

static STREAMS: Mutex<Vec<Stream>> = Mutex::new(Vec::new());
static CHOICE: Mutex<Option<Choice>> = Mutex::new(None);
static ON: AtomicBool = AtomicBool::new(false);
/// Goes up with every change of the choice.
static VERSION: AtomicU64 = AtomicU64::new(1);
/// Goes up with every press of the sentence button: odd while recording.
static RECORDING: AtomicU64 = AtomicU64::new(0);
static TESTING: AtomicBool = AtomicBool::new(false);
static PLAYING_BACK: AtomicBool = AtomicBool::new(false);
/// A microphone was already open when the tables were changed: its format is not known.
static STRANGER: AtomicBool = AtomicBool::new(false);
static HEARD: Mutex<Option<Instant>> = Mutex::new(None);

thread_local! {
   /// The test's own thread, which changes the voice by itself.
   static OURS: Cell<bool> = const { Cell::new(false) };
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
   what.lock().unwrap_or_else(PoisonError::into_inner)
}

fn opened(client: usize, flags: u32, format: *const u8) {
   if OURS.get() || format.is_null() {
      return;
   }
   // SAFETY: the format Windows was just given, which took it.
   let format = unsafe { Format::read(format) };
   let mut streams = lock(&STREAMS);
   streams.retain(|stream| stream.client != client);
   let Some(format) = format.filter(|_| flags & AUDCLNT_STREAMFLAGS_LOOPBACK == 0) else {
      return;
   };
   // the ones long closed
   if streams.len() >= 32 {
      streams.remove(0);
   }
   streams.push(Stream {
      client,
      capture: 0,
      format,
      changer: None,
      pressed: RECORDING.load(Ordering::Relaxed),
      sound: Vec::new(),
      bytes: Vec::new(),
   });
}

unsafe extern "system" fn initialize(
   this: *mut c_void,
   mode: i32,
   flags: u32,
   length: i64,
   period: i64,
   format: *const u8,
   session: *const GUID,
) -> HRESULT {
   let original = INITIALIZED.get().expect("set before the table is changed");
   // SAFETY: the original's own arguments.
   let answer = unsafe { original(this, mode, flags, length, period, format, session) };
   if answer.is_ok() {
      opened(this.addr(), flags, format);
   }
   answer
}

unsafe extern "system" fn initialize_shared(
   this: *mut c_void,
   flags: u32,
   period: u32,
   format: *const u8,
   session: *const GUID,
) -> HRESULT {
   let original = INITIALIZED_SHARED.get().expect("set before the table is changed");
   // SAFETY: the original's own arguments.
   let answer = unsafe { original(this, flags, period, format, session) };
   if answer.is_ok() {
      opened(this.addr(), flags, format);
   }
   answer
}

unsafe extern "system" fn get_service(
   this: *mut c_void,
   kind: *const GUID,
   out: *mut *mut c_void,
) -> HRESULT {
   let original = SERVICED.get().expect("set before the table is changed");
   // SAFETY: the original's own arguments.
   let answer = unsafe { original(this, kind, out) };
   // SAFETY: both were just read and written by Windows.
   if answer.is_ok() && !OURS.get() && unsafe { *kind } == IAudioCaptureClient::IID {
      // SAFETY: as above.
      let capture = unsafe { *out }.addr();
      let mut streams = lock(&STREAMS);
      // the address may have been another, closed one's
      streams.iter_mut().filter(|stream| stream.capture == capture).for_each(|stream| stream.capture = 0);
      if let Some(stream) = streams.iter_mut().find(|stream| stream.client == this.addr()) {
         stream.capture = capture;
         log::info!("O2 Voice: Discord opened a microphone, {:?}", stream.format);
      }
   }
   answer
}

unsafe extern "system" fn get_buffer(
   this: *mut c_void,
   data: *mut *mut u8,
   frames: *mut u32,
   flags: *mut u32,
   position: *mut u64,
   when: *mut u64,
) -> HRESULT {
   let original = BUFFERED.get().expect("set before the table is changed");
   // SAFETY: the original's own arguments.
   let answer = unsafe { original(this, data, frames, flags, position, when) };
   if answer == S_OK
      && ON.load(Ordering::Relaxed)
      && !OURS.get()
      && !data.is_null()
      && !frames.is_null()
      && !flags.is_null()
   {
      let _ = std::panic::catch_unwind(|| {
         // SAFETY: what Windows just wrote for its caller.
         unsafe { change(this.addr(), data, *frames as usize, flags) };
      });
   }
   answer
}

/// # Safety
///
/// `data` holds `frames` frames of the recording `capture` reads.
unsafe fn change(capture: usize, data: *mut *mut u8, frames: usize, flags: *mut u32) {
   let mut streams = lock(&STREAMS);
   let Some(stream) = streams.iter_mut().find(|stream| stream.capture == capture) else {
      if !STRANGER.swap(true, Ordering::Relaxed) {
         log::info!("O2 Voice: a recording from before it was turned on, left as it is");
      }
      return;
   };
   if frames == 0 {
      return;
   }
   // SAFETY: as the caller promises.
   let silent = unsafe { *flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || (*data).is_null() };
   if silent {
      stream.sound.clear();
      stream.sound.resize(frames, 0.0);
   } else {
      // SAFETY: as above, in the format it was opened with.
      let bytes = unsafe { slice::from_raw_parts(*data, frames * stream.format.frame()) };
      stream.format.take(bytes, &mut stream.sound);
   }
   let changer = changer(&mut stream.changer, &mut stream.pressed, stream.format.rate);
   changer.run(&mut stream.sound);
   PLAYING_BACK.store(changer.playing_back(), Ordering::Relaxed);
   stream.format.give(&stream.sound, &mut stream.bytes);
   // SAFETY: the reader is done with it before it asks again, which is when the bytes change.
   unsafe {
      *data = stream.bytes.as_mut_ptr();
      *flags &= !(AUDCLNT_BUFFERFLAGS_SILENT.0 as u32);
   }
   *lock(&HEARD) = Some(Instant::now());
}

/// The changer in `slot`, made anew when something else was chosen.
fn changer<'slot>(
   slot: &'slot mut Option<(u64, Changer)>,
   pressed: &mut u64,
   rate: u32,
) -> &'slot mut Changer {
   let version = VERSION.load(Ordering::Acquire);
   if slot.as_ref().is_none_or(|(made, _)| *made != version) {
      let mut new = Changer::new(rate, &lock(&CHOICE).clone().unwrap_or_default());
      if let Some((_, old)) = slot {
         new.follow(old);
      }
      *slot = Some((version, new));
   }
   let changer = &mut slot.as_mut().expect("just made").1;
   let press = RECORDING.load(Ordering::Relaxed);
   if press != *pressed {
      *pressed = press;
      changer.record(press % 2 == 1);
   }
   changer
}

/// # Safety
///
/// `table` is a class's table of functions with more than `place` of them.
unsafe fn swap(table: *mut usize, place: usize, new: usize) -> windows::core::Result<()> {
   // SAFETY: as the caller promises. The page gets its protection back.
   unsafe {
      let slot = table.add(place);
      let mut old = PAGE_PROTECTION_FLAGS(0);
      // a table sits among constants, which never run: no need to keep the page executable
      if VirtualProtect(slot.cast(), size_of::<usize>(), PAGE_READWRITE, &raw mut old).is_err() {
         VirtualProtect(slot.cast(), size_of::<usize>(), PAGE_EXECUTE_READWRITE, &raw mut old)?;
      }
      ptr::write_volatile(slot, new);
      VirtualProtect(slot.cast(), size_of::<usize>(), old, &raw mut old)
   }
}

fn device(flow: EDataFlow) -> windows::core::Result<IAudioClient3> {
   // SAFETY: COM is ready on this thread.
   unsafe {
      let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
      all.GetDefaultAudioEndpoint(flow, eCommunications)?.Activate(CLSCTX_ALL, None)
   }
}

/// Points Windows' tables here. A recording of the speakers shows where they are: opening it turns
/// no microphone on, and it is never started.
fn install() -> windows::core::Result<()> {
   // SAFETY: plain COM on a thread of ours; the tables outlive it, as Windows keeps the library
   // loaded while Discord holds an audio client, and we hold one for good.
   unsafe {
      let (client, flags) = match device(eRender) {
         Ok(client) => (client, AUDCLNT_STREAMFLAGS_LOOPBACK),
         Err(_) => (device(eCapture)?, 0),
      };
      let format = client.GetMixFormat()?;
      let ready = client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, format, None);
      CoTaskMemFree(Some(format.cast()));
      ready?;
      let capture: IAudioCaptureClient = client.GetService()?;

      let clients = *client.as_raw().cast::<*mut usize>();
      let captures = *capture.as_raw().cast::<*mut usize>();
      let _ = INITIALIZED.set(transmute::<usize, Initialize>(*clients.add(INITIALIZE)));
      let _ =
         INITIALIZED_SHARED.set(transmute::<usize, InitializeShared>(*clients.add(INITIALIZE_SHARED)));
      let _ = SERVICED.set(transmute::<usize, GetService>(*clients.add(GET_SERVICE)));
      let _ = BUFFERED.set(transmute::<usize, GetBuffer>(*captures.add(GET_BUFFER)));
      swap(captures, GET_BUFFER, get_buffer as *const () as usize)?;
      swap(clients, INITIALIZE, initialize as *const () as usize)?;
      swap(clients, INITIALIZE_SHARED, initialize_shared as *const () as usize)?;
      swap(clients, GET_SERVICE, get_service as *const () as usize)?;

      // whoever asked for the plain interface may have been given another table
      let plain: IAudioClient = client.cast()?;
      if *plain.as_raw().cast::<*mut usize>() != clients {
         log::warn!("O2 Voice: Windows has two kinds of audio client, one is left alone");
      }
      std::mem::forget((client, capture, plain));
   }
   Ok(())
}

/// Once, on a thread of its own: it waits for Windows' audio service.
fn ready() {
   static ASKED: AtomicBool = AtomicBool::new(false);
   if ASKED.swap(true, Ordering::AcqRel) {
      return;
   }
   let spawned = thread::Builder::new().name("o2cord voice".to_owned()).spawn(|| {
      // SAFETY: a thread of ours.
      let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
      match install() {
         Ok(()) => log::info!("O2 Voice: ready"),
         Err(err) => {
            log::warn!("O2 Voice: {err}");
            ASKED.store(false, Ordering::Release);
         },
      }
   });
   if let Err(err) = spawned {
      log::warn!("O2 Voice: {err}");
   }
}

// ---------------------------------------------------------------- hear yourself

const TEST_RATE: u32 = 48_000;

/// Plays the changed microphone until the test is turned off.
fn test() -> windows::core::Result<()> {
   // SAFETY: plain COM on a thread of ours, as Windows' documentation has it.
   unsafe {
      let format = WAVEFORMATEX {
         wFormatTag:      3,
         nChannels:       1,
         nSamplesPerSec:  TEST_RATE,
         nAvgBytesPerSec: TEST_RATE * 4,
         nBlockAlign:     4,
         wBitsPerSample:  32,
         cbSize:          0,
      };
      let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
      let (mic, ear) = (device(eCapture)?, device(eRender)?);
      mic.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &raw const format, None)?;
      ear.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &raw const format, None)?;
      let from: IAudioCaptureClient = mic.GetService()?;
      let to: IAudioRenderClient = ear.GetService()?;
      let room = ear.GetBufferSize()?;
      mic.Start()?;
      ear.Start()?;
      let mut sound = Vec::new();
      let mut slot = None;
      let mut pressed = RECORDING.load(Ordering::Relaxed);
      while TESTING.load(Ordering::Relaxed) {
         while from.GetNextPacketSize()? > 0 {
            let (mut data, mut frames, mut state) = (ptr::null_mut(), 0, 0);
            from.GetBuffer(&raw mut data, &raw mut frames, &raw mut state, None, None)?;
            sound.clear();
            if state & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
               sound.resize(frames as usize, 0.0_f32);
            } else {
               sound.extend_from_slice(slice::from_raw_parts(data.cast::<f32>(), frames as usize));
            }
            from.ReleaseBuffer(frames)?;
            let changer = changer(&mut slot, &mut pressed, TEST_RATE);
            changer.run(&mut sound);
            PLAYING_BACK.store(changer.playing_back(), Ordering::Relaxed);
            // what does not fit is dropped, so a slow moment adds no delay
            let fits = (room - ear.GetCurrentPadding()?).min(frames);
            if fits > 0 {
               let out = to.GetBuffer(fits)?;
               ptr::copy_nonoverlapping(sound.as_ptr(), out.cast::<f32>(), fits as usize);
               to.ReleaseBuffer(fits, 0)?;
            }
         }
         thread::sleep(Duration::from_millis(4));
      }
      mic.Stop()?;
      ear.Stop()
   }
}

fn set_testing(on: bool) {
   if TESTING.swap(on, Ordering::AcqRel) || !on {
      return;
   }
   let spawned = thread::Builder::new().name("o2cord voice test".to_owned()).spawn(|| {
      OURS.set(true);
      // SAFETY: a thread of ours.
      let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
      if let Err(err) = test() {
         log::warn!("O2 Voice: the test: {err}");
      }
      TESTING.store(false, Ordering::Release);
   });
   if spawned.is_err() {
      TESTING.store(false, Ordering::Release);
   }
}

/// `phoenix.ui.voice(what, value)`: `set` takes the choice as JSON, `record` and `test` take `on`
/// or nothing. The answer says what it is doing.
pub fn run(what: &str, value: &str) -> String {
   ready();
   match what {
      "set" => match serde_json::from_str::<Choice>(value) {
         Ok(new) => {
            let mut choice = lock(&CHOICE);
            if new.on && !ON.load(Ordering::Relaxed) {
               STRANGER.store(false, Ordering::Relaxed);
            }
            ON.store(new.on, Ordering::Relaxed);
            let differs = choice.as_ref().is_none_or(|old| Choice { on: new.on, ..old.clone() } != new);
            *choice = Some(new);
            if differs {
               VERSION.fetch_add(1, Ordering::AcqRel);
            }
         },
         Err(err) => log::warn!("O2 Voice: {err}"),
      },
      "record" => {
         if (RECORDING.load(Ordering::Relaxed) % 2 == 1) != (value == "on") {
            RECORDING.fetch_add(1, Ordering::Relaxed);
         }
      },
      "test" => set_testing(value == "on"),
      _ => {},
   }
   let hearing = lock(&HEARD).is_some_and(|at| at.elapsed() < Duration::from_secs(1));
   let testing = TESTING.load(Ordering::Relaxed);
   serde_json::json!({
      "hearing": hearing,
      "testing": testing,
      "recording": RECORDING.load(Ordering::Relaxed) % 2 == 1,
      "playing": (hearing || testing) && PLAYING_BACK.load(Ordering::Relaxed),
      "rejoin": STRANGER.load(Ordering::Relaxed) && !hearing,
   })
   .to_string()
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn sounds_survive_every_format() {
      for (bits, float) in [(16, false), (24, false), (32, false), (32, true)] {
         let format = Format { rate: 48_000, channels: 2, bits, float };
         let sound = vec![0.0, 0.5, -0.5, 0.25, -1.0];
         let (mut bytes, mut again) = (Vec::new(), Vec::new());
         format.give(&sound, &mut bytes);
         assert_eq!(bytes.len(), sound.len() * format.frame());
         format.take(&bytes, &mut again);
         for (before, after) in sound.iter().zip(&again) {
            assert!((before - after).abs() < 0.001, "{bits} {float}: {before} {after}");
         }
      }
   }

   /// Opens this PC's microphone for a moment, as Discord does, and looks at what comes through.
   /// Nothing of it is kept. cargo test -- --ignored a_microphone
   #[test]
   #[ignore = "opens the microphone"]
   fn a_microphone_is_changed() {
      // SAFETY: a test of our own.
      unsafe {
         let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
         install().expect("the tables");
         for plain in [false, true] {
            // recording a sentence silences the microphone, which is easy to tell from a real one
            run("set", r#"{"on":true,"voice":"robot"}"#);
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
            let device = all.GetDefaultAudioEndpoint(eCapture, eCommunications).unwrap();
            let mic: IAudioClient = if plain {
               device.Activate(CLSCTX_ALL, None).unwrap()
            } else {
               device.Activate::<IAudioClient3>(CLSCTX_ALL, None).unwrap().cast().unwrap()
            };
            let format = mic.GetMixFormat().unwrap();
            println!("{:?}", Format::read(format.cast()));
            mic.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 1_000_000, 0, format, None).unwrap();
            let read = Format::read(format.cast()).unwrap();
            let from: IAudioCaptureClient = mic.GetService().unwrap();
            mic.Start().unwrap();
            let mut heard = [0_usize, 0];
            for (round, recording) in ["off", "on"].into_iter().enumerate() {
               run("record", recording);
               let until = Instant::now() + Duration::from_millis(700);
               while Instant::now() < until {
                  while from.GetNextPacketSize().unwrap() > 0 {
                     let (mut data, mut frames, mut state) = (ptr::null_mut(), 0, 0);
                     from.GetBuffer(&raw mut data, &raw mut frames, &raw mut state, None, None).unwrap();
                     let mut sound = Vec::new();
                     read.take(slice::from_raw_parts(data, frames as usize * read.frame()), &mut sound);
                     heard[round] += sound.iter().filter(|x| x.abs() > 1e-6).count();
                     from.ReleaseBuffer(frames).unwrap();
                  }
                  thread::sleep(Duration::from_millis(5));
               }
            }
            run("record", "off");
            mic.Stop().unwrap();
            let state = run("state", "");
            println!("plain {plain}: {heard:?} samples with sound, {state}");
            assert!(state.contains("\"hearing\":true"), "Discord's way in is not ours");
         }
      }
   }
}
