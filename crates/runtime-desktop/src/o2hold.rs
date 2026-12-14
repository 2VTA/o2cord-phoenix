//! o2cord stands back from a Discord it can't run on, so that Discord stays on
//! its new app.
//!
//! A Discord update can change the code o2cord hooks. If Discord then fails to
//! start a few times in a row, it gives up on its new app and goes back to the
//! classic one, and o2cord with it. So before anything is hooked, this looks at
//! how Discord's last starts went. After too many bad ones, this start gets
//! nothing from o2cord: Discord opens as it is, and all that runs is a look for
//! an o2cord that fixes it. A new o2cord or a new Discord ends the wait, and so
//! does a day, in case the bad starts were not o2cord's doing.

use std::{
   fs,
   path::{
      Path,
      PathBuf,
   },
   time::{
      Duration,
      SystemTime,
      UNIX_EPOCH,
   },
};

/// Failed starts Discord counted in a row. It leaves its new app on the start
/// that finds three of them, before the app is even up.
const FAILED_STARTS: u64 = 2;
/// o2cord's own count (`safe_mode`): sessions in a row that ended within a
/// minute. Plugins are already off from the third.
const BAD_SESSIONS: u32 = 4;
const WAIT: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
   Run,
   /// Standing back since an earlier start.
   Held,
   /// Standing back from this one on.
   Hold,
}

/// `boot_state` is Discord's own note of its starts, `held` what was written
/// down the last time o2cord stood back and how long ago.
fn verdict(boot_state: &str, bad_sessions: u32, version: &str, held: Option<(&str, Duration)>, key: &str) -> Verdict {
   if held.is_some_and(|(was, age)| was == key && age < WAIT) {
      return Verdict::Held;
   }
   let state: serde_json::Value = serde_json::from_str(boot_state).unwrap_or_default();
   let failed = if state["version"].as_str() == Some(version) {
      state["attempts"].as_u64().unwrap_or(0)
   } else {
      0
   };
   if failed >= FAILED_STARTS || bad_sessions >= BAD_SESSIONS {
      Verdict::Hold
   } else {
      Verdict::Run
   }
}

/// `boot_state` with no failed starts in it.
fn forgiven(boot_state: &str) -> Option<String> {
   let mut state: serde_json::Value = serde_json::from_str(boot_state).ok()?;
   *state.as_object_mut()?.get_mut("attempts")? = 0.into();
   Some(state.to_string())
}

/// What has to change for o2cord to be tried again: Discord or o2cord itself.
fn key(version: &str, loader: &Path) -> Option<String> {
   let about = fs::metadata(loader).ok()?;
   let changed = about.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
   Some(format!("{version} {} {changed}", about.len()))
}

/// The version of the Discord this is, from its `phoenix-<version>` folder.
fn version() -> Option<String> {
   let exe = std::env::current_exe().ok()?;
   Some(exe.parent()?.file_name()?.to_str()?.strip_prefix("phoenix-")?.to_owned())
}

/// Where the last stand-back is written down, one for each Discord.
fn note_of(loader: &Path) -> Option<PathBuf> {
   let exe = std::env::current_exe().ok()?;
   let channel = exe.parent()?.parent()?.file_name()?.to_str()?.to_ascii_lowercase();
   Some(loader.with_file_name(format!("held-{channel}.txt")))
}

/// Whether this start is left alone. `home` is o2cord's data folder. Asked
/// before anything is hooked.
pub fn held_back(home: &Path) -> bool {
   let (Some(version), Ok(loader)) = (version(), crate::managed::loaded_path()) else {
      return false;
   };
   let (Some(key), Some(note)) = (key(&version, &loader), note_of(&loader)) else {
      return false;
   };
   let read = |path: PathBuf| fs::read_to_string(path).unwrap_or_default();
   let boot_state = home.parent().map(|dir| read(dir.join("boot-state"))).unwrap_or_default();
   let bad = read(home.join("unclean-starts")).trim().parse().unwrap_or(0);
   let was = read(note.clone());
   let age = fs::metadata(&note)
      .and_then(|about| about.modified())
      .ok()
      .and_then(|at| SystemTime::now().duration_since(at).ok());
   let held = age.map(|age| (was.trim(), age));
   let found = verdict(&boot_state, bad, &version, held, &key);
   match found {
      Verdict::Run => {
         let _ = fs::remove_file(&note);
         return false;
      },
      Verdict::Hold => {
         let _ = fs::write(&note, &key);
         let _ = fs::write(home.join("unclean-starts"), "0");
         tell(
            "o2cord couldn't run on this Discord, so Discord opened without it.\n\no2cord comes back by \
             itself once it is updated.",
         );
      },
      Verdict::Held => {},
   }
   // Those starts were o2cord's doing: Discord is not to count them against its
   // new app.
   if let Some(path) = home.parent().map(|dir| dir.join("boot-state"))
      && let Some(fresh) = forgiven(&boot_state)
   {
      let _ = fs::write(path, fresh);
   }
   log::warn!("o2cord stands back from Discord {version} this start");
   crate::o2update::rescue(home.join("plugins"));
   true
}

/// A message of Windows' own, as nothing of Discord's is hooked to draw one.
pub(crate) fn tell(text: &'static str) {
   let _ = std::thread::Builder::new().name("o2cord-held".to_owned()).spawn(move || {
      let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
      let (text, title) = (wide(text), wide("o2cord"));
      // SAFETY: both strings are NUL-terminated and live through the call.
      let answer = unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), 0x0005_0040) };
      log::info!("o2cord's message was closed ({answer})");
   });
}

#[link(name = "user32")]
unsafe extern "system" {
   fn MessageBoxW(window: *mut std::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
}

#[cfg(test)]
mod tests {
   use super::*;

   fn state(version: &str, attempts: u32) -> String {
      format!(r#"{{"schema":1,"version":"{version}","attempts":{attempts},"started_at":1}}"#)
   }

   #[test]
   fn a_few_failed_starts_are_not_enough() {
      for attempts in 0..2 {
         assert_eq!(verdict(&state("2", attempts), 3, "2", None, "k"), Verdict::Run);
      }
      assert_eq!(verdict("", 0, "2", None, "k"), Verdict::Run);
   }

   #[test]
   fn it_stands_back_before_discord_gives_up() {
      assert_eq!(verdict(&state("2", 2), 0, "2", None, "k"), Verdict::Hold);
      let after = forgiven(&state("2", 2)).unwrap();
      assert_eq!(verdict(&after, 0, "2", None, "k"), Verdict::Run);
      assert!(after.contains(r#""version":"2""#) && forgiven("").is_none());
      assert_eq!(verdict(&state("2", 0), 4, "2", None, "k"), Verdict::Hold);
      // failures of the Discord before this one say nothing about this one
      assert_eq!(verdict(&state("1", 5), 0, "2", None, "k"), Verdict::Run);
   }

   #[test]
   fn a_new_o2cord_or_a_new_day_tries_again() {
      let hour = Duration::from_secs(3600);
      assert_eq!(verdict(&state("2", 0), 0, "2", Some(("k", hour)), "k"), Verdict::Held);
      assert_eq!(verdict(&state("2", 0), 0, "2", Some(("old", hour)), "k"), Verdict::Run);
      assert_eq!(verdict(&state("2", 0), 0, "2", Some(("k", WAIT)), "k"), Verdict::Run);
   }
}
