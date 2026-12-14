//! o2cord: the ways Discord is opened go through o2cord.
//!
//! o2cord is only in the Discord that its launcher starts. Somebody who quits
//! Discord and opens it again from Discord's own icon, or has it open with
//! Windows, got plain Discord and thought o2cord was gone. So while Discord is
//! set to its new app, its shortcuts (Start menu, desktop, taskbar) and its
//! "open with Windows" entry open `open-discord.exe`, a copy of o2cord's launcher
//! which opens plain Discord whenever o2cord is not there.
//!
//! Done at every start and then every minute, since Discord writes its shortcuts
//! again when it updates, which is often while it is open.
//! Nothing of Discord's own files is changed, and o2cord's uninstaller points
//! everything back.

use std::{
   ffi::OsString,
   fs,
   os::windows::ffi::{
      OsStrExt as _,
      OsStringExt as _,
   },
   path::{
      Path,
      PathBuf,
   },
   time::Duration,
};

use windows::{
   Win32::{
      System::{
         Com::{
            CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
            CoCreateInstance,
            CoInitializeEx,
            CoTaskMemFree,
            IPersistFile,
            STGM_READ,
         },
         Registry::{
            HKEY_CURRENT_USER,
            REG_SZ,
            RRF_RT_REG_SZ,
            RegGetValueW,
            RegSetKeyValueW,
         },
      },
      UI::Shell::{
         FOLDERID_Desktop,
         FOLDERID_Programs,
         FOLDERID_UserPinned,
         IShellLinkW,
         KF_FLAG_DEFAULT,
         SHGetKnownFolderPath,
         ShellLink,
      },
   },
   core::{
      GUID,
      HSTRING,
      Interface as _,
      PCWSTR,
      w,
   },
};

/// Discord's own work at its start is over by then, its shortcuts included.
const AFTER: Duration = Duration::from_secs(20);
/// An update is put in place while Discord runs, and it may be closed soon after.
const EVERY: Duration = Duration::from_secs(60);
/// The starter may have to be downloaded, which is not tried every minute.
const AFTER_FAILING: Duration = Duration::from_secs(30 * 60);

const STARTER: &str = "open-discord.exe";
/// In a launcher that can be a [`STARTER`]: older ones know nothing of it.
const MARK: &[u8] = b"o2cord: opens as open-discord";
const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const MAX_PATH: usize = 260;

/// The Discord this is, by its folder in `%LOCALAPPDATA%`.
struct Discord {
   root:    PathBuf,
   /// `Discord.exe`, and the name of its entry in [`RUN`] without the ending.
   program: String,
   channel: &'static str,
}

pub fn install() {
   let _ = std::thread::Builder::new().name("o2cord-start-points".to_owned()).spawn(|| {
      std::thread::sleep(AFTER);
      // SAFETY: this thread is ours and uses COM for nothing else.
      let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
      loop {
         let wait = match route() {
            Ok(Some(changed)) => {
               log::info!("start points: {changed} of Discord's own now open o2cord");
               EVERY
            },
            Ok(None) => EVERY,
            Err(why) => {
               log::warn!("start points: {why}");
               AFTER_FAILING
            },
         };
         std::thread::sleep(wait);
      }
   });
}

fn route() -> Result<Option<usize>, String> {
   let Some(discord) = this() else {
      return Ok(None);
   };
   if !chose_phoenix(&fs::read_to_string(discord.root.join("launcher_settings.toml")).unwrap_or_default()) {
      return Ok(None); // Discord's own icon opens the classic app, which is not ours to change
   }
   let starter = starter()?;
   let mut changed = 0;
   for link in links() {
      match retarget(&link, &discord, &starter) {
         Ok(true) => changed += 1,
         Ok(false) => {},
         Err(err) => log::warn!("start points: {}: {err}", link.display()),
      }
   }
   changed += usize::from(open_with_windows(&discord, &starter));
   Ok((changed > 0).then_some(changed))
}

fn this() -> Option<Discord> {
   let exe = std::env::current_exe().ok()?;
   let root = exe.parent()?.parent()?.to_path_buf();
   let channel = match root.file_name()?.to_str()?.to_ascii_lowercase().as_str() {
      "discord" => "stable",
      "discordptb" => "ptb",
      "discordcanary" => "canary",
      _ => return None,
   };
   Some(Discord { program: exe.file_name()?.to_str()?.to_owned(), root, channel })
}

/// What Discord writes down when its new app is switched on.
fn chose_phoenix(settings: &str) -> bool {
   settings.lines().any(|line| {
      line.split_once('=').is_some_and(|(key, value)| {
         key.trim() == "distribution" && value.trim().trim_matches(['"', '\'']) == "phoenix"
      })
   })
}

/// `open-discord.exe` in o2cord's folder, made from the launcher beside the
/// loader, or from the release's where that one is from before it could be.
fn starter() -> Result<PathBuf, String> {
   let dir = crate::o2update::loader_dir()?;
   let path = dir.parent().ok_or("o2cord's folder was not found")?.join(STARTER);
   let able = |bytes: &Vec<u8>| bytes.windows(MARK.len()).any(|part| part == MARK);
   let have = fs::read(&path).ok();
   let launcher = match fs::read(dir.join(crate::o2update::LAUNCHER)).ok().filter(able) {
      Some(bytes) => bytes,
      None if have.as_ref().is_some_and(able) => return Ok(path),
      None => crate::o2update::launcher()?,
   };
   if have.as_ref() != Some(&launcher) {
      let part = path.with_extension("part");
      fs::write(&part, &launcher)
         .and_then(|()| fs::rename(&part, &path))
         .map_err(|err| format!("{}: {err}", path.display()))?;
   }
   Ok(path)
}

fn folder(id: &GUID) -> Option<PathBuf> {
   // SAFETY: the string is read before it is freed.
   unsafe {
      let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
      let found = PathBuf::from(OsString::from_wide(path.as_wide()));
      CoTaskMemFree(Some(path.as_ptr().cast()));
      Some(found)
   }
}

/// Every shortcut in the Start menu, on the desktop and pinned to the taskbar.
fn links() -> Vec<PathBuf> {
   let programs = folder(&FOLDERID_Programs);
   [
      programs.as_ref().map(|dir| dir.join("Discord Inc")),
      programs,
      folder(&FOLDERID_Desktop),
      folder(&FOLDERID_UserPinned).map(|dir| dir.join("TaskBar")),
   ]
   .into_iter()
   .flatten()
   .filter_map(|dir| fs::read_dir(dir).ok())
   .flatten()
   .filter_map(|entry| Some(entry.ok()?.path()))
   .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("lnk")))
   .collect()
}

/// Whether a shortcut to `target` with `args` opens `discord`.
fn opens(discord: &Discord, target: &Path, args: &str) -> bool {
   let same = |left: &Path, right: &Path| left.as_os_str().eq_ignore_ascii_case(right.as_os_str());
   let program = |path: &Path| path.file_name().is_some_and(|name| name.eq_ignore_ascii_case(&discord.program));
   let Some(dir) = target.parent() else {
      return false;
   };
   if same(dir, &discord.root) {
      return program(target)
         || (target.file_name().is_some_and(|name| name.eq_ignore_ascii_case("Update.exe"))
            && args.to_ascii_lowercase().contains(&discord.program.to_ascii_lowercase()));
   }
   // the new app itself, as pinning its window used to leave it
   program(target)
      && dir.parent().is_some_and(|root| same(root, &discord.root))
      && dir.file_name().is_some_and(|name| name.to_string_lossy().starts_with("phoenix-"))
}

fn text(buffer: &[u16]) -> OsString {
   OsString::from_wide(buffer.split(|&unit| unit == 0).next().unwrap_or_default())
}

/// Whether the shortcut opened `discord`, and opens `starter` now.
fn retarget(path: &Path, discord: &Discord, starter: &Path) -> windows::core::Result<bool> {
   // SAFETY: COM is ready on this thread, and the buffers outlive their calls.
   unsafe {
      let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
      let file: IPersistFile = link.cast()?;
      file.Load(&HSTRING::from(path.as_os_str()), STGM_READ)?;
      let (mut target, mut args, mut icon) = ([0; MAX_PATH], [0; 1024], [0; MAX_PATH]);
      link.GetPath(&mut target, std::ptr::null_mut(), 0)?;
      link.GetArguments(&mut args)?;
      let mut index = 0;
      link.GetIconLocation(&mut icon, &raw mut index)?;
      let target = PathBuf::from(text(&target));
      if !opens(discord, &target, &text(&args).to_string_lossy()) {
         return Ok(false);
      }
      // Without an icon of its own a shortcut shows its target's.
      if text(&icon).is_empty() {
         link.SetIconLocation(&HSTRING::from(discord.root.join(&discord.program).as_os_str()), 0)?;
      }
      link.SetPath(&HSTRING::from(starter.as_os_str()))?;
      link.SetArguments(&HSTRING::from(format!("--channel {}", discord.channel)))?;
      file.Save(None, true)?;
   }
   Ok(true)
}

/// The same for "open Discord with Windows", when the user has that on.
fn open_with_windows(discord: &Discord, starter: &Path) -> bool {
   let name = HSTRING::from(discord.program.trim_end_matches(".exe"));
   let mut buffer = [0_u16; 2048];
   let mut size = u32::try_from(size_of_val(&buffer)).unwrap_or_default();
   // SAFETY: the buffer is as large as said.
   let read = unsafe {
      RegGetValueW(
         HKEY_CURRENT_USER,
         RUN,
         &name,
         RRF_RT_REG_SZ,
         None,
         Some(buffer.as_mut_ptr().cast()),
         Some(&raw mut size),
      )
   };
   if read.is_err() {
      return false;
   }
   let Some(line) = run_line(discord, starter, &text(&buffer).to_string_lossy()) else {
      return false;
   };
   let line: Vec<u16> = std::ffi::OsStr::new(&line).encode_wide().chain([0]).collect();
   let size = u32::try_from(line.len() * 2).unwrap_or_default();
   // SAFETY: a NUL-terminated string of the size given.
   unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, RUN, &name, REG_SZ.0, Some(line.as_ptr().cast()), size) }.is_ok()
}

/// What to run instead of `line`, when that opens `discord`.
fn run_line(discord: &Discord, starter: &Path, line: &str) -> Option<String> {
   let (target, rest) = line.strip_prefix('"')?.split_once('"')?;
   if !opens(discord, Path::new(target), rest) {
      return None;
   }
   let quiet = if rest.contains("--start-inactive") { " -- --start-inactive" } else { "" };
   Some(format!("\"{}\" --channel {}{quiet}", starter.display(), discord.channel))
}

#[cfg(test)]
mod tests {
   use super::*;

   fn discord() -> Discord {
      Discord {
         root:    PathBuf::from(r"C:\Users\a b\AppData\Local\Discord"),
         program: "Discord.exe".to_owned(),
         channel: "stable",
      }
   }

   #[test]
   fn only_shortcuts_of_this_discord_are_changed() {
      let is = |target: &str, args: &str| opens(&discord(), Path::new(target), args);
      assert!(is(r"C:\Users\a b\AppData\Local\Discord\Discord.exe", "--processStart Discord.exe"));
      assert!(is(r"c:\users\a b\appdata\local\discord\update.exe", "--processStart Discord.exe"));
      assert!(is(r"C:\Users\a b\AppData\Local\Discord\phoenix-2.0.1\Discord.exe", ""));
      assert!(!is(r"C:\Users\a b\AppData\Local\Discord\app-1.0.1\Discord.exe", ""));
      assert!(!is(r"C:\Users\a b\AppData\Local\Discord\Update.exe", "--uninstall"));
      assert!(!is(r"C:\Users\a b\AppData\Local\DiscordCanary\DiscordCanary.exe", ""));
      assert!(!is(r"C:\Users\a b\AppData\Local\o2cord\phoenix\o2cord-phoenix.exe", "--channel stable"));
      assert!(!is("", ""));
   }

   #[test]
   fn opening_with_windows_stays_in_the_background() {
      let starter = Path::new(r"C:\o\open-discord.exe");
      let line = r#""C:\Users\a b\AppData\Local\Discord\Discord.exe" --processStart Discord.exe --process-start-args "--start-inactive""#;
      assert_eq!(
         run_line(&discord(), starter, line).as_deref(),
         Some(r#""C:\o\open-discord.exe" --channel stable -- --start-inactive"#)
      );
      assert_eq!(run_line(&discord(), starter, r#""C:\o\open-discord.exe" --channel stable"#), None);
   }

   #[test]
   fn the_choice_of_app_is_read() {
      assert!(chose_phoenix("distribution = \"phoenix\"\n"));
      assert!(!chose_phoenix("distribution = \"app\"\n"));
      assert!(!chose_phoenix(""));
   }
}
