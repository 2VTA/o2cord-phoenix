//! o2cord: which server is open, for what looks different from server to
//! server ([`phoenix_runtime::pictures::server`]).
//!
//! Phoenix keeps the channel it shows in the `selected` row of its store and
//! writes it on every change, so the file that write goes to is looked at a few
//! times a second and the row read only after one. The store is never held
//! open: Phoenix deletes it when somebody signs out.

use std::{
   fs,
   path::{
      Path,
      PathBuf,
   },
   thread,
   time::{
      Duration,
      SystemTime,
   },
};

use phoenix_runtime::{
   pictures,
   store,
};

const STEP: Duration = Duration::from_millis(60);

pub fn install() {
   let started = thread::Builder::new()
      .name("o2cord-open-server".to_owned())
      .spawn(watch);
   if let Err(err) = started {
      log::warn!("open server: {err}, pictures stay the same in every server");
   }
}

fn watch() {
   let mut seen = None;
   let mut told = false;
   loop {
      thread::sleep(STEP);
      let Some(files) = phoenix_runtime::state().map(|state| state.files_dir()) else {
         continue;
      };
      let written = last_write(&files);
      if written.is_none() || written == seen {
         continue;
      }
      let Some(server) = written.as_ref().and_then(|(database, _)| server(database)) else {
         continue;
      };
      seen = written;
      if !told {
         told = true;
         log::info!("open server: known");
      }
      if pictures::set_server(server) != server {
         crate::server_look::changed();
      }
   }
}

/// The store of the account in front, and when it was written to last.
fn last_write(files: &Path) -> Option<(PathBuf, SystemTime)> {
   let database = store::database(files).ok()?;
   let written = [database.with_extension("sqlite-wal"), database.clone()]
      .iter()
      .filter_map(|file| fs::metadata(file).ok()?.modified().ok())
      .max()?;
   Some((database, written))
}

/// The server in `database`'s `selected` row, 0 for direct messages.
fn server(database: &Path) -> Option<u64> {
   let selected = store::meta(database, "selected").ok()??;
   let selected = serde_json::from_str::<serde_json::Value>(&selected).ok()?;
   let none = |name: &str| selected.get(name).is_none_or(serde_json::Value::is_null);
   pictures::set_friends(none("guild_id") && none("channel_id"));
   pictures::set_channel(selected.get("channel_id").and_then(|id| id.as_str()?.parse().ok()).unwrap_or(0));
   Some(
      selected
         .get("guild_id")
         .and_then(serde_json::Value::as_str)
         .and_then(|id| id.parse().ok())
         .unwrap_or(0),
   )
}
