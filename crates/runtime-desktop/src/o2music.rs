//! o2cord: one song at a time behind everything, from a sound file on this PC or
//! a link straight to one, played by Windows' own player.

use std::{
   fs,
   sync::{
      Mutex,
      PoisonError,
   },
};

use windows::{
   Foundation::Uri,
   Media::{
      Core::MediaSource,
      Playback::{
         MediaPlaybackState,
         MediaPlayer,
      },
   },
   Storage::Streams::{
      DataWriter,
      InMemoryRandomAccessStream,
   },
   core::HSTRING,
};

/// The largest sound file read from this PC.
const LARGEST: u64 = 80 * 1024 * 1024;

static PLAYER: Mutex<Option<MediaPlayer>> = Mutex::new(None);

fn kind(file: &[u8]) -> &'static str {
   match file {
      [b'O', b'g', b'g', b'S', ..] => "audio/ogg",
      [b'R', b'I', b'F', b'F', ..] => "audio/wav",
      [b'f', b'L', b'a', b'C', ..] => "audio/flac",
      [_, _, _, _, b'f', b't', b'y', b'p', ..] => "audio/mp4",
      _ => "audio/mpeg",
   }
}

fn source(from: &str) -> Result<MediaSource, String> {
   let failed = |err: windows::core::Error| err.to_string();
   if from.starts_with("https://") || from.starts_with("http://") {
      let link = Uri::CreateUri(&HSTRING::from(from)).map_err(failed)?;
      return MediaSource::CreateFromUri(&link).map_err(failed);
   }
   if fs::metadata(from).map_err(|err| err.to_string())?.len() > LARGEST {
      return Err("that file is over 80 MB".to_owned());
   }
   let file = fs::read(from).map_err(|err| err.to_string())?;
   let stream = || -> windows::core::Result<MediaSource> {
      let stream = InMemoryRandomAccessStream::new()?;
      let writer = DataWriter::CreateDataWriter(&stream)?;
      writer.WriteBytes(&file)?;
      writer.StoreAsync()?.join()?;
      writer.FlushAsync()?.join()?;
      writer.DetachStream()?;
      stream.Seek(0)?;
      MediaSource::CreateFromStream(&stream, &HSTRING::from(kind(&file)))
   };
   stream().map_err(failed)
}

fn start(from: &str, volume: f64, repeat: bool) -> Result<MediaPlayer, String> {
   let source = source(from)?;
   let player = || -> windows::core::Result<MediaPlayer> {
      let player = MediaPlayer::new()?;
      // Not the PC's "now playing": the keyboard's music keys stay with other music.
      player.CommandManager()?.SetIsEnabled(false)?;
      player.SetVolume(volume.clamp(0.0, 1.0))?;
      player.SetIsLoopingEnabled(repeat)?;
      player.SetSource(&source)?;
      player.Play()?;
      Ok(player)
   };
   player().map_err(|err| err.to_string())
}

fn stop(player: &mut Option<MediaPlayer>) {
   if let Some(player) = player.take() {
      let _ = player.Pause();
      let _ = player.Close();
   }
}

/// What the player is doing, after doing `action`: `"playing"`, `"paused"`, `""`
/// for nothing, or why it could not.
pub fn run(action: &str, from: &str, volume: f64, repeat: bool) -> String {
   let mut player = PLAYER.lock().unwrap_or_else(PoisonError::into_inner);
   match action {
      "play" => {
         stop(&mut player);
         match start(from, volume, repeat) {
            Ok(new) => *player = Some(new),
            Err(why) => return why,
         }
         return "playing".to_owned();
      },
      "stop" => stop(&mut player),
      _ => {},
   }
   let Some(player) = player.as_ref() else {
      return String::new();
   };
   match action {
      "pause" => {
         let _ = player.Pause();
         return "paused".to_owned();
      },
      "resume" => {
         let _ = player.Play();
         return "playing".to_owned();
      },
      "volume" => {
         let _ = player.SetVolume(volume.clamp(0.0, 1.0));
      },
      _ => {},
   }
   match player.PlaybackSession().and_then(|session| session.PlaybackState()) {
      Ok(MediaPlaybackState::Paused | MediaPlaybackState::None) => "paused".to_owned(),
      _ => "playing".to_owned(),
   }
}
