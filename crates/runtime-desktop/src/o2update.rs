//! o2cord: updates from o2cord's own releases on GitHub, and nowhere else.
//!
//! A release holds `update.json` (the build number, a line of notes and each
//! file's SHA-256) and the files beside it. Only `o2cord.dll` and our own
//! plugins can be named. Every file is downloaded and checked before the first
//! one is written, and the loader is written last, so a failed update leaves the
//! old build in charge. Asking sends nothing about the user: they are plain
//! downloads.
//!
//! Testers (the developer and the accounts on o2cord's debug list) also look at
//! the `debug` release, which gets a build before everyone does. Whether an
//! account is on the list is decided here; the list is downloaded, nothing is
//! sent.

use std::{
   fmt::Write as _,
   fs,
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Mutex,
      PoisonError,
   },
};

use sha2::{
   Digest as _,
   Sha256,
};

/// Raise with every public release, together with the release's `update.json`.
pub const BUILD: u64 = 10;

/// What people call `build`: build 10 is 1.0, 11 is 1.1 and 20 is 2.0.
pub fn named(build: u64) -> String {
   if build < 10 {
      format!("build {build}")
   } else {
      format!("{}.{}", build / 10, build % 10)
   }
}

const RELEASE: &str = "https://github.com/2VTA/o2cord-phoenix/releases/latest/download/";
/// The testers' release: a pre-release, so it is never the latest one.
const DEBUG_RELEASE: &str = "https://github.com/2VTA/o2cord-phoenix/releases/download/debug/";
const TESTERS: &str =
   "https://raw.githubusercontent.com/2VTA/o2cord/main/update-package/public/debug-access.json";
const MANIFEST: &str = "update.json";
const LOADER: &str = "o2cord.dll";
pub(crate) const LAUNCHER: &str = "o2cord-phoenix.exe";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
   pub build: u64,
   pub notes: String,
   /// Name and SHA-256 in hex.
   pub files: Vec<(String, String)>,
   /// Found in the testers' release, so its files are there.
   pub debug: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
   Idle,
   Checking,
   Current,
   Available(Release),
   Installing,
   /// Written to disk; a restart loads it.
   Ready(u64),
   Failed(String),
}

static STATUS: Mutex<Status> = Mutex::new(Status::Idle);

pub fn status() -> Status {
   STATUS.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

fn set(status: Status) {
   *STATUS.lock().unwrap_or_else(PoisonError::into_inner) = status;
   crate::settings::refresh();
}

/// Moves to `next` unless something is already running.
fn begin(next: Status) -> Option<Status> {
   let mut status = STATUS.lock().unwrap_or_else(PoisonError::into_inner);
   if matches!(*status, Status::Checking | Status::Installing) {
      return None;
   }
   Some(std::mem::replace(&mut *status, next))
}

/// The names a release may write: the loader and o2cord's own plugins.
fn allowed(name: &str) -> bool {
   name == LOADER
      || name
         .strip_prefix("o2cord-")
         .and_then(|rest| rest.strip_suffix(".js"))
         .is_some_and(|middle| {
            !middle.is_empty()
               && middle
                  .bytes()
                  .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
         })
}

fn parse(body: &[u8]) -> Result<Release, String> {
   let bad = |what: &str| format!("the release's list is wrong: {what}");
   let value: serde_json::Value = serde_json::from_slice(body).map_err(|_| bad("not JSON"))?;
   let build = value["build"].as_u64().ok_or_else(|| bad("no build number"))?;
   let mut files = Vec::new();
   for file in value["files"].as_array().ok_or_else(|| bad("no files"))? {
      let name = file["name"].as_str().ok_or_else(|| bad("a file has no name"))?;
      let sum = file["sha256"].as_str().ok_or_else(|| bad("a file has no checksum"))?;
      if !allowed(name) {
         return Err(bad("a file that is not o2cord's"));
      }
      if sum.len() != 64 || !sum.bytes().all(|byte| byte.is_ascii_hexdigit()) {
         return Err(bad("a checksum is not SHA-256"));
      }
      files.push((name.to_owned(), sum.to_ascii_lowercase()));
   }
   if !files.iter().any(|(name, _)| name == LOADER) {
      return Err(bad("o2cord.dll is missing"));
   }
   Ok(Release {
      build,
      notes: value["notes"].as_str().unwrap_or_default().to_owned(),
      files,
      debug: false,
   })
}

/// The accounts on the debug list.
fn testers(body: &[u8]) -> Vec<u64> {
   let value: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
   value["users"]
      .as_array()
      .into_iter()
      .flatten()
      .filter_map(|user| user.as_str()?.parse().ok())
      .collect()
}

/// Whether the account on screen gets builds first. Waits for the sign-in, which
/// the check at start is ahead of.
fn is_tester() -> bool {
   for _ in 0..120 {
      if let Some(user) = phoenix_runtime::account::current_user() {
         return crate::o2dev::is_dev()
            || phoenix_runtime::fetch::get(TESTERS).is_ok_and(|body| testers(&body).contains(&user));
      }
      std::thread::sleep(std::time::Duration::from_secs(1));
   }
   false
}

fn sha256(bytes: &[u8]) -> String {
   Sha256::digest(bytes).iter().fold(String::new(), |mut hex, byte| {
      let _ = write!(hex, "{byte:02x}");
      hex
   })
}

/// One file of the release at `base`.
fn get(base: &str, name: &str) -> Result<Vec<u8>, String> {
   phoenix_runtime::fetch::get(&format!("{base}{name}")).map_err(|err| format!("{name}: {err}"))
}

/// The testers' release, when it is ahead of both this build and `public`. There
/// being none is the usual case.
fn ahead(public: Option<&Release>) -> Option<Release> {
   let floor = public.map_or(BUILD, |release| release.build);
   let mut release = newer(&|name| get(DEBUG_RELEASE, name), floor).ok()??;
   release.debug = true;
   Some(release)
}

fn offer(release: Release, tell: bool) {
   log::info!("o2update: build {} is out (this is {BUILD})", release.build);
   set(Status::Available(release));
   if tell {
      phoenix_ui_desktop::toast("o2cord has an update. Open Settings > Updates.");
   }
}

/// The release's launcher. Its checksum is on the list apart from the files, as
/// builds before 7 refuse a list that names a program.
pub(crate) fn launcher() -> Result<Vec<u8>, String> {
   let list: serde_json::Value =
      serde_json::from_slice(&get(RELEASE, MANIFEST)?).map_err(|_| "the release's list is not JSON")?;
   let sum = list["launcher"].as_str().ok_or("the release has no launcher")?;
   let bytes = get(RELEASE, LAUNCHER)?;
   if !sum.eq_ignore_ascii_case(&sha256(&bytes)) {
      return Err(format!("{LAUNCHER} did not match its checksum"));
   }
   Ok(bytes)
}

/// How a release's file is downloaded, which the tests stand in for.
type Get<'a> = &'a dyn Fn(&str) -> Result<Vec<u8>, String>;

/// The newest release, when it is newer than `build`.
fn newer(get: Get<'_>, build: u64) -> Result<Option<Release>, String> {
   let release = parse(&get(MANIFEST)?)?;
   Ok((release.build > build).then_some(release))
}

fn path_of(loader_dir: &Path, plugins: &Path, name: &str) -> PathBuf {
   if name == LOADER {
      loader_dir.join(name)
   } else {
      plugins.join(name)
   }
}

/// Downloads what differs from the installed files and puts it in place.
fn apply(get: Get<'_>, release: &Release, loader_dir: &Path, plugins: &Path) -> Result<(), String> {
   let mut fresh = Vec::new();
   for (name, sum) in &release.files {
      let path = path_of(loader_dir, plugins, name);
      if fs::read(&path).is_ok_and(|have| sha256(&have) == *sum) {
         continue;
      }
      let bytes = get(name)?;
      if sha256(&bytes) != *sum {
         return Err(format!("{name} did not match its checksum, so nothing was changed"));
      }
      fresh.push((name.as_str(), path, bytes));
   }
   // The loader goes last: until it is replaced, this build still offers the update.
   fresh.sort_by_key(|(name, ..)| *name == LOADER);
   fs::create_dir_all(plugins).map_err(|err| format!("{}: {err}", plugins.display()))?;
   for (name, path, bytes) in fresh {
      let failed = |err: std::io::Error| format!("{name}: {err}");
      let part = path.with_extension("part");
      fs::write(&part, bytes).map_err(failed)?;
      if name == LOADER && path.exists() {
         // A loaded dll can't be overwritten, but it can be renamed.
         let old = path.with_extension("old.dll");
         let _ = fs::remove_file(&old);
         fs::rename(&path, &old).map_err(failed)?;
         if let Err(err) = fs::rename(&part, &path) {
            let _ = fs::rename(&old, &path);
            return Err(failed(err));
         }
      } else {
         fs::rename(&part, &path).map_err(failed)?;
      }
   }
   Ok(())
}

/// The folder of the loaded `o2cord.dll`.
pub(crate) fn loader_dir() -> Result<PathBuf, String> {
   crate::managed::loaded_path()?
      .parent()
      .map(Path::to_path_buf)
      .ok_or_else(|| "o2cord's folder was not found".to_owned())
}

/// Asks in the background. `tell` shows a toast when there is something new.
pub fn check(tell: bool) {
   let Some(before) = begin(Status::Checking) else {
      return;
   };
   // An installed update stays installed, whatever the releases say now.
   if matches!(before, Status::Ready(_)) {
      set(before);
      return;
   }
   crate::settings::refresh();
   std::thread::spawn(move || {
      let found = newer(&|name| get(RELEASE, name), BUILD);
      let public = found.as_ref().ok().cloned().flatten();
      match found {
         Ok(Some(release)) => offer(release, tell),
         Ok(None) => set(Status::Current),
         Err(why) => {
            log::info!("o2update: {why}");
            set(Status::Failed(why));
         },
      }
      // Asked after the public answer is up: the sign-in may take a while.
      if is_tester()
         && let Some(release) = ahead(public.as_ref())
         && !matches!(status(), Status::Installing | Status::Ready(_))
      {
         offer(release, tell);
      }
   });
}

pub fn install() {
   let Status::Available(release) = status() else {
      return;
   };
   if begin(Status::Installing).is_none() {
      return;
   }
   crate::settings::refresh();
   std::thread::spawn(move || {
      let done = loader_dir().and_then(|dir| {
         let plugins = phoenix_runtime::state().ok_or("o2cord has not started yet")?.plugins_dir();
         let base = if release.debug { DEBUG_RELEASE } else { RELEASE };
         apply(&|name| get(base, name), &release, &dir, &plugins)
      });
      match done {
         Ok(()) => {
            log::info!("o2update: build {} is in place", release.build);
            set(Status::Ready(release.build));
         },
         Err(why) => {
            log::warn!("o2update: {why}");
            set(Status::Failed(why));
         },
      }
   });
}

/// While o2cord stands back from a Discord it can't run on (`o2hold`), this is
/// all of it that runs: it waits for a newer build and puts it in place, so the
/// next start has it.
pub(crate) fn rescue(plugins: PathBuf) {
   let direct = |name: &str| {
      let answer = crate::fetch::send(&phoenix_runtime::fetch::Request {
         url:              format!("{RELEASE}{name}"),
         method:           "GET".to_owned(),
         headers:          Vec::new(),
         body:             None,
         follow_redirects: true,
      })
      .map_err(|err| format!("{name}: {err}"))?;
      if (200..300).contains(&answer.status) {
         Ok(answer.body)
      } else {
         Err(format!("{name}: HTTP {}", answer.status))
      }
   };
   let _ = std::thread::Builder::new().name("o2cord-rescue".to_owned()).spawn(move || {
      loop {
         let done = newer(&direct, BUILD).and_then(|found| {
            let Some(release) = found else {
               return Ok(false);
            };
            apply(&direct, &release, &loader_dir()?, &plugins).map(|()| true)
         });
         match done {
            Ok(true) => {
               crate::o2hold::tell("o2cord is updated. Quit Discord and open it again to get it back.");
               return;
            },
            Ok(false) => {},
            Err(why) => log::warn!("o2update: {why}"),
         }
         std::thread::sleep(std::time::Duration::from_secs(30 * 60));
      }
   });
}

/// Removes the loader the last update replaced.
pub fn sweep() {
   if let Ok(dir) = loader_dir() {
      let _ = fs::remove_file(dir.join(LOADER).with_extension("old.dll"));
   }
}

/// The channel of the Discord this is running in, as the launcher names it.
fn channel() -> &'static str {
   let folder = std::env::current_exe().ok().and_then(|exe| {
      exe.parent()?
         .parent()?
         .file_name()
         .map(|name| name.to_string_lossy().to_ascii_lowercase())
   });
   match folder.as_deref() {
      Some("discordptb") => "ptb",
      Some("discordcanary") => "canary",
      _ => "stable",
   }
}

/// The command that opens this Discord with o2cord, for a pinned taskbar button.
pub(crate) fn relaunch_command() -> String {
   match loader_dir() {
      Ok(dir) => format!("\"{}\" --channel {}", dir.join(LAUNCHER).display(), channel()),
      Err(_) => std::env::current_exe().map_or_else(|_| String::new(), |exe| format!("\"{}\"", exe.display())),
   }
}

/// Starts o2cord's launcher, which waits for this Discord to exit, then exits.
/// Returns only when it could not.
pub fn restart() -> Result<(), String> {
   let launcher = loader_dir()?.join(LAUNCHER);
   std::process::Command::new(&launcher)
      .args(["--channel", channel(), "--wait-pid", &std::process::id().to_string()])
      .spawn()
      .map_err(|err| format!("{}: {err}", launcher.display()))?;
   // Asked for, so it must not count towards safe mode.
   crate::safe_mode::settle();
   std::process::exit(0);
}

#[cfg(test)]
mod tests {
   use super::{
      allowed,
      apply,
      fs,
      newer,
      parse,
      sha256,
      testers,
   };

   /// Stands in for the release: `files` by name.
   fn serve(files: Vec<(&'static str, Vec<u8>)>) -> impl Fn(&str) -> Result<Vec<u8>, String> {
      move |asked| {
         files
            .iter()
            .find(|(name, _)| *name == asked)
            .map(|(_, body)| body.clone())
            .ok_or_else(|| format!("{asked}: 404"))
      }
   }

   fn list(build: u64, files: &[(&str, &[u8])]) -> Vec<u8> {
      let files: Vec<_> = files
         .iter()
         .map(|(name, bytes)| serde_json::json!({ "name": name, "sha256": sha256(bytes) }))
         .collect();
      serde_json::to_vec(&serde_json::json!({ "build": build, "notes": "n", "files": files })).unwrap()
   }

   fn folder(name: &str) -> std::path::PathBuf {
      let dir = std::env::temp_dir().join(format!("o2update-{name}-{}", std::process::id()));
      let _ = fs::remove_dir_all(&dir);
      fs::create_dir_all(dir.join("plugins")).unwrap();
      fs::write(dir.join("o2cord.dll"), b"old loader").unwrap();
      fs::write(dir.join("plugins/o2cord-badges.js"), b"old badges").unwrap();
      dir
   }

   #[test]
   fn testers_are_the_ids_on_the_list() {
      assert_eq!(testers(br#"{ "users": ["679448781233848321", "x", 5] }"#), [679_448_781_233_848_321]);
      assert!(testers(b"<html>").is_empty());
   }

   #[test]
   fn only_o2cords_own_names_can_be_written() {
      assert!(allowed("o2cord.dll"));
      assert!(allowed("o2cord-message-logger.js"));
      for name in [
         "evil.dll",
         "o2cord-.js",
         "o2cord-..\\x.js",
         "o2cord-a/b.js",
         "../o2cord.dll",
         "o2cord-x.js.exe",
         "o2cord-phoenix.exe",
      ] {
         assert!(!allowed(name), "{name}");
      }
   }

   #[test]
   fn a_list_without_the_loader_or_with_a_stranger_is_refused() {
      assert!(parse(&list(3, &[("o2cord-badges.js", b"a")])).is_err());
      assert!(parse(&list(3, &[("o2cord.dll", b"a"), ("x.js", b"b")])).is_err());
      assert!(parse(b"<html>").is_err());
      assert_eq!(parse(&list(3, &[("o2cord.dll", b"a")])).unwrap().build, 3);
   }

   #[test]
   fn a_newer_release_replaces_the_files_and_keeps_the_old_loader() {
      let dir = folder("good");
      let files: [(&str, &[u8]); 3] = [
         ("o2cord.dll", b"new loader"),
         ("o2cord-badges.js", b"new badges"),
         ("o2cord-themes.js", b"added"),
      ];
      let get = serve(vec![
         ("update.json", list(3, &files)),
         ("o2cord.dll", b"new loader".to_vec()),
         ("o2cord-badges.js", b"new badges".to_vec()),
         ("o2cord-themes.js", b"added".to_vec()),
      ]);
      assert!(newer(&get, 3).unwrap().is_none());
      let release = newer(&get, 2).unwrap().unwrap();
      apply(&get, &release, &dir, &dir.join("plugins")).unwrap();
      assert_eq!(fs::read(dir.join("o2cord.dll")).unwrap(), b"new loader");
      assert_eq!(fs::read(dir.join("o2cord.old.dll")).unwrap(), b"old loader");
      assert_eq!(fs::read(dir.join("plugins/o2cord-badges.js")).unwrap(), b"new badges");
      assert_eq!(fs::read(dir.join("plugins/o2cord-themes.js")).unwrap(), b"added");
      let _ = fs::remove_dir_all(dir);
   }

   #[test]
   fn a_file_that_does_not_match_changes_nothing() {
      let dir = folder("bad");
      let files: [(&str, &[u8]); 2] = [("o2cord.dll", b"new loader"), ("o2cord-badges.js", b"new badges")];
      let get = serve(vec![
         ("update.json", list(3, &files)),
         ("o2cord.dll", b"tampered".to_vec()),
         ("o2cord-badges.js", b"new badges".to_vec()),
      ]);
      let release = newer(&get, 2).unwrap().unwrap();
      assert!(apply(&get, &release, &dir, &dir.join("plugins")).is_err());
      assert_eq!(fs::read(dir.join("o2cord.dll")).unwrap(), b"old loader");
      assert_eq!(fs::read(dir.join("plugins/o2cord-badges.js")).unwrap(), b"old badges");
      let _ = fs::remove_dir_all(dir);
   }
}
