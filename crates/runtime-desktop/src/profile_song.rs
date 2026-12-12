//! o2cord: the song on somebody's profile, played while the profile is open.
//!
//! Nothing tells when a profile closes, so while its song's profile is open the
//! view it was drawn in is asked to draw again now and then: a profile that
//! does not come back is closed. Windows' own player plays the file, which is
//! read once and kept for the next opening.

use std::{
   collections::HashMap,
   ffi::c_void,
   ptr,
   sync::{
      LazyLock,
      Mutex,
      PoisonError,
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::pictures::{
   self,
   Song,
};
use windows::{
   Foundation::TimeSpan,
   Media::{
      Core::MediaSource,
      Playback::{
         MediaPlayer,
         MediaPlayerAudioCategory,
      },
   },
   Storage::Streams::{
      DataWriter,
      InMemoryRandomAccessStream,
   },
   core::HSTRING,
};

use crate::redraw::{
   self,
   Target,
};

/// How often the open profile is asked to draw again.
const ASK: Duration = Duration::from_millis(350);
/// Not drawn for this long: closed. Several asks, so a busy moment is no close.
const CLOSED: Duration = Duration::from_millis(1300);
const STEP: Duration = Duration::from_millis(50);
/// Short: some of the songs are half a second long.
const FADE_IN: u32 = 2;
const FADE_OUT: u32 = 12;
/// The largest song file, over what Callie takes.
const LARGEST: usize = 4 * 1024 * 1024;

/// The profile with a song that is open. It goes by its song: the small and the
/// full profile of one person can have different colors, and going from one to
/// the other is still the same visit.
struct Open {
   url:   String,
   drawn: Instant,
}

static OPEN: Mutex<Option<Open>> = Mutex::new(None);
static FILES: LazyLock<Mutex<HashMap<String, Vec<u8>>>> = LazyLock::new(Mutex::default);

/// # Safety
///
/// Called while GPUI renders a profile, with that render's window and app.
pub unsafe fn drawn(colors: [u32; 2], window: usize, app: usize) {
   let Some(song) = pictures::song(colors[0], colors[1]) else {
      return;
   };
   // SAFETY: the render's own app and window.
   unsafe {
      redraw::observe_app(ptr::with_exposed_provenance_mut::<c_void>(app));
      redraw::capture(Target::Profile, ptr::with_exposed_provenance_mut(window));
   }
   let now = Instant::now();
   let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(open) = open.as_mut().filter(|open| open.url == song.url) {
      open.drawn = now;
      return;
   }
   *open = Some(Open {
      url:   song.url.clone(),
      drawn: now,
   });
   drop(open);
   let spawned = thread::Builder::new()
      .name("o2cord profile song".to_owned())
      .spawn(move || follow(&song));
   if let Err(err) = spawned {
      log::warn!("profile song: {err}");
   }
}

/// Whether the profile with the song at `url` is still the open one, asking it
/// to draw.
fn still_open(url: &str) -> bool {
   let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
   let Some(current) = open.as_ref().filter(|open| open.url == url) else {
      return false;
   };
   if current.drawn.elapsed() > CLOSED {
      *open = None;
      return false;
   }
   drop(open);
   redraw::invalidate(&[Target::Profile]);
   true
}

/// Plays `song`, then waits for its profile to close, so that only opening the
/// profile again plays it again.
fn follow(song: &Song) {
   let player = match start(song) {
      Ok(player) => {
         log::info!("profile song: playing {}", song.url);
         Some(player)
      },
      Err(err) => {
         log::warn!("profile song: {}: {err}", song.url);
         None
      },
   };
   if let Some(player) = &player {
      let end = Instant::now() + Duration::from_secs_f64(song.length.max(0.5));
      let mut step = 0_u32;
      let mut asked = Instant::now();
      let open = loop {
         if step < FADE_IN {
            step += 1;
            let _ = player.SetVolume(song.volume * f64::from(step) / f64::from(FADE_IN));
         }
         thread::sleep(STEP);
         if Instant::now() >= end {
            break true;
         }
         if asked.elapsed() >= ASK {
            asked = Instant::now();
            if !still_open(&song.url) {
               break false;
            }
         }
      };
      for left in (0..FADE_OUT).rev() {
         let _ = player.SetVolume(song.volume * f64::from(left) / f64::from(FADE_OUT));
         thread::sleep(STEP);
      }
      let _ = player.Pause();
      let _ = player.Close();
      log::info!("profile song: {}", if open { "played to its end" } else { "the profile closed" });
   }
   while still_open(&song.url) {
      thread::sleep(ASK);
   }
}

fn start(song: &Song) -> Result<MediaPlayer, String> {
   let file = file(&song.url)?;
   let kind = if file.starts_with(b"OggS") {
      "audio/ogg"
   } else if file.starts_with(b"RIFF") {
      "audio/wav"
   } else {
      "audio/mpeg"
   };
   play(&file, kind, song.start).map_err(|err| err.to_string())
}

fn play(file: &[u8], kind: &str, from: f64) -> windows::core::Result<MediaPlayer> {
   let stream = InMemoryRandomAccessStream::new()?;
   let writer = DataWriter::CreateDataWriter(&stream)?;
   writer.WriteBytes(file)?;
   writer.StoreAsync()?.join()?;
   writer.FlushAsync()?.join()?;
   writer.DetachStream()?;
   stream.Seek(0)?;
   let player = MediaPlayer::new()?;
   // Not the PC's "now playing": the keyboard's music keys stay with the music.
   player.CommandManager()?.SetIsEnabled(false)?;
   player.SetAudioCategory(MediaPlayerAudioCategory::SoundEffects)?;
   player.SetVolume(0.0)?;
   player.SetSource(&MediaSource::CreateFromStream(&stream, &HSTRING::from(kind))?)?;
   player.Play()?;
   if from > 0.0 {
      #[expect(clippy::cast_possible_truncation, reason = "at most an hour")]
      player.PlaybackSession()?.SetPosition(TimeSpan {
         Duration: (from * 10_000_000.0) as i64,
      })?;
   }
   Ok(player)
}

fn file(url: &str) -> Result<Vec<u8>, String> {
   if let Some(file) = FILES.lock().unwrap_or_else(PoisonError::into_inner).get(url) {
      return Ok(file.clone());
   }
   let answer = phoenix_runtime::fetch::send(&phoenix_runtime::fetch::Request {
      url: url.to_owned(),
      method: "GET".to_owned(),
      headers: Vec::new(),
      body: None,
      follow_redirects: true,
   })
   .map_err(|err| err.to_string())?;
   if answer.status != 200 || answer.body.is_empty() || answer.body.len() > LARGEST {
      return Err(format!("status {}, {} bytes", answer.status, answer.body.len()));
   }
   FILES
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(url.to_owned(), answer.body.clone());
   Ok(answer.body)
}

#[cfg(test)]
mod tests {
   use super::*;

   /// Needs sound and the files of this PC: O2_SONGS=<folder> cargo test -- --ignored songs
   #[test]
   #[ignore = "plays sound"]
   fn songs_play() {
      let folder = std::env::var("O2_SONGS").expect("O2_SONGS");
      for entry in std::fs::read_dir(folder).expect("the folder") {
         let path = entry.expect("an entry").path();
         let bytes = std::fs::read(&path).expect("the file");
         let kind = if bytes.starts_with(b"OggS") { "audio/ogg" } else { "audio/mpeg" };
         let player = play(&bytes, kind, 0.0).expect("a player");
         thread::sleep(Duration::from_millis(900));
         let session = player.PlaybackSession().expect("a session");
         println!(
            "{}: {:?}, {:?} of {:?}",
            path.display(),
            session.PlaybackState(),
            session.Position().map(|at| at.Duration / 10_000),
            session.NaturalDuration().map(|at| at.Duration / 10_000)
         );
         player.Close().expect("closed");
      }
   }
}
