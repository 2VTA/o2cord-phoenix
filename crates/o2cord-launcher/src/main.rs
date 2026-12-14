//! `o2cord-phoenix.exe`: starts Discord Phoenix with `o2cord.dll` (beside this program) loaded.
//!
//! That is all it does. It never uses the network, never writes to the registry, and never touches Discord's files.
//!
//! A copy of it named `open-discord.exe`, a folder above, is what Discord's own shortcuts open once o2cord is in (see
//! `start_points.rs` in the runtime). That one opens plain Discord whenever o2cord can't or shouldn't be in it: the user
//! went back to the classic app, removed o2cord, or something is missing.
//!
//! `--channel stable|ptb|canary` picks the Discord to start (Stable first by default).
//! `--wait-pid <pid>` waits for that process to end first; Discord's own restart uses it.
//! Everything after `--` is handed to Discord.
//!
//! The way in (start suspended, queue `LoadLibraryW`) follows Sunbird's launcher, EUPL-1.2, sunbird-tools/sunbird.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

/// How the runtime knows this launcher can be `open-discord.exe`.
#[cfg(windows)]
const MARK: &str = "o2cord: opens as open-discord";

#[cfg(not(windows))]
fn main() {
   eprintln!("o2cord-phoenix only runs on Windows");
}

#[cfg(windows)]
fn main() {
   if let Err(why) = win::run() {
      win::alert(&why);
      std::process::exit(1);
   }
}

#[cfg(windows)]
mod win {
   use std::{
      env,
      ffi::{OsStr, OsString, c_void},
      fs, io,
      os::windows::ffi::OsStrExt,
      path::{Path, PathBuf},
      ptr,
   };

   type Handle = *mut c_void;

   #[repr(C)]
   struct ProcessInformation {
      process:    Handle,
      thread:     Handle,
      process_id: u32,
      thread_id:  u32,
   }

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn CreateProcessW(
         app: *const u16, command: *mut u16, pa: *const c_void, ta: *const c_void, inherit: i32, flags: u32,
         env: *const c_void, dir: *const u16, startup: *const c_void, info: *mut ProcessInformation,
      ) -> i32;
      fn VirtualAllocEx(process: Handle, at: *const c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
      fn WriteProcessMemory(process: Handle, at: *mut c_void, from: *const c_void, size: usize, wrote: *mut usize) -> i32;
      fn GetModuleHandleW(name: *const u16) -> Handle;
      fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
      fn QueueUserAPC(function: *mut c_void, thread: Handle, data: usize) -> u32;
      fn ResumeThread(thread: Handle) -> u32;
      fn TerminateProcess(process: Handle, code: u32) -> i32;
      fn CloseHandle(handle: Handle) -> i32;
      fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
      fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
   }
   #[link(name = "user32")]
   unsafe extern "system" {
      fn MessageBoxW(window: Handle, text: *const u16, caption: *const u16, kind: u32) -> i32;
   }

   const CREATE_SUSPENDED: u32 = 0x4;
   const MEM_COMMIT_RESERVE: u32 = 0x3000;
   const PAGE_READWRITE: u32 = 0x4;
   const SYNCHRONIZE: u32 = 0x0010_0000;

   /// Each channel's folder in `%LOCALAPPDATA%` and its program's name.
   const CHANNELS: [(&str, &str, &str); 3] = [
      ("stable", "Discord", "Discord.exe"),
      ("ptb", "DiscordPTB", "DiscordPTB.exe"),
      ("canary", "DiscordCanary", "DiscordCanary.exe"),
   ];

   fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
      text.as_ref().encode_wide().chain([0]).collect()
   }

   pub fn alert(text: &str) {
      eprintln!("{text}");
      // SAFETY: both strings are NUL-terminated and live through the call.
      unsafe { MessageBoxW(ptr::null_mut(), wide(text).as_ptr(), wide("o2cord").as_ptr(), 0x10) };
   }

   fn check(ok: bool) -> io::Result<()> {
      if ok { Ok(()) } else { Err(io::Error::last_os_error()) }
   }

   /// Whether the user's choice in Discord is its new app, as Discord writes it down.
   fn chose_phoenix(root: &Path) -> bool {
      fs::read_to_string(root.join("launcher_settings.toml")).is_ok_and(|text| {
         text.lines().any(|line| {
            line.split_once('=').is_some_and(|(key, value)| {
               key.trim() == "distribution" && value.trim().trim_matches(['"', '\'']) == "phoenix"
            })
         })
      })
   }

   /// Opens Discord as its own shortcuts do, with nothing of o2cord in it.
   fn plain(root: &Path, program: &str, passed: &[OsString]) -> Result<(), String> {
      let mut discord = std::process::Command::new(root.join(program));
      discord.args(["--processStart", program]).current_dir(root);
      if !passed.is_empty() {
         discord.arg("--process-start-args").arg(passed.join(OsStr::new(" ")));
      }
      discord.spawn().map(drop).map_err(|err| format!("Discord couldn't be opened: {err}"))
   }

   /// The newest `phoenix-<version>` in a channel's folder that holds its program.
   fn newest_phoenix(root: &Path, program: &str) -> Option<PathBuf> {
      let version = |dir: &Path| -> Option<Vec<u32>> {
         let name = dir.file_name()?.to_str()?.strip_prefix("phoenix-")?;
         name.split('.').map(|part| part.parse().ok()).collect()
      };
      fs::read_dir(root)
         .ok()?
         .filter_map(|entry| Some(entry.ok()?.path()))
         .filter(|dir| dir.join(program).is_file())
         .filter_map(|dir| Some((version(&dir)?, dir)))
         .max()
         .map(|(_, dir)| dir)
   }

   /// Windows' own quoting rules, so a path with spaces stays one argument.
   fn quote(command: &mut Vec<u16>, arg: &OsStr) {
      const QUOTE: u16 = b'"' as u16;
      const SLASH: u16 = b'\\' as u16;
      command.push(QUOTE);
      let mut slashes = 0;
      for unit in arg.encode_wide() {
         if unit == SLASH {
            slashes += 1;
         } else {
            if unit == QUOTE {
               command.extend(std::iter::repeat_n(SLASH, slashes + 1));
            }
            slashes = 0;
         }
         command.push(unit);
      }
      command.extend(std::iter::repeat_n(SLASH, slashes));
      command.push(QUOTE);
   }

   pub fn run() -> Result<(), String> {
      std::hint::black_box(crate::MARK);
      let mut channel: Option<String> = None;
      let mut passed: Vec<OsString> = Vec::new();
      let mut args = env::args_os().skip(1);
      while let Some(arg) = args.next() {
         match arg.to_str() {
            Some("--") => {
               passed.extend(args.by_ref());
            },
            Some("--channel") => channel = args.next().and_then(|name| name.into_string().ok()),
            Some("--wait-pid") => {
               if let Some(pid) = args.next().and_then(|pid| pid.to_str()?.parse().ok()) {
                  wait(pid);
               }
            },
            _ => passed.push(arg),
         }
      }

      let me = env::current_exe().map_err(|err| format!("o2cord couldn't find its own folder: {err}"))?;
      let local = env::var_os("LOCALAPPDATA").map(PathBuf::from).ok_or("Windows didn't say where AppData is.")?;
      let mut dll = me.with_file_name("o2cord.dll");
      // Opened from one of Discord's own shortcuts, so Discord has to open whatever happens.
      if me.file_stem().is_some_and(|name| name.eq_ignore_ascii_case("open-discord")) {
         let (_, folder, program) = CHANNELS
            .into_iter()
            .find(|(name, ..)| channel.as_deref().unwrap_or("stable") == *name)
            .ok_or("There is no such Discord.")?;
         let root = local.join(folder);
         dll = me.with_file_name("phoenix").join("o2cord.dll");
         if !dll.is_file() || !chose_phoenix(&root) || newest_phoenix(&root, program).is_none() {
            return plain(&root, program, &passed);
         }
      }
      if !dll.is_file() {
         return Err(format!("o2cord.dll is missing. It should be beside this program:\n{}", dll.display()));
      }
      let (name, dir, program) = CHANNELS
         .into_iter()
         .filter(|(name, ..)| channel.as_deref().is_none_or(|asked| asked == *name))
         .find_map(|(name, folder, program)| Some((name, newest_phoenix(&local.join(folder), program)?, program)))
         .ok_or(
            "Discord Phoenix isn't on this PC yet.\n\nOpen Discord > Settings > Phoenix, switch to it once, then open \
             o2cord again.",
         )?;

      // Discord restarts itself through these, so o2cord stays on after a restart.
      // SAFETY: nothing else runs in this process yet.
      unsafe {
         env::set_var("SUNBIRD_RESTART_EXE", &me);
         env::set_var("SUNBIRD_RESTART_ARGS", format!("--channel {name} --"));
      }
      launch(&dir.join(program), &dir, &dll, &passed)
         .map_err(|err| format!("o2cord couldn't start Discord: {err}\n\nAn antivirus may have stopped it."))
   }

   fn wait(pid: u32) {
      // SAFETY: the handle is only waited on and closed once.
      unsafe {
         let process = OpenProcess(SYNCHRONIZE, 0, pid);
         if !process.is_null() {
            WaitForSingleObject(process, 15_000);
            CloseHandle(process);
         }
      }
   }

   fn launch(exe: &Path, dir: &Path, dll: &Path, args: &[OsString]) -> io::Result<()> {
      let mut command = Vec::new();
      quote(&mut command, exe.as_os_str());
      for arg in args {
         command.push(u16::from(b' '));
         quote(&mut command, arg);
      }
      command.push(0);
      let mut startup = [0_u64; 13]; // STARTUPINFOW, of which only its size must be set
      startup[0] = 104;
      let mut info =
         ProcessInformation { process: ptr::null_mut(), thread: ptr::null_mut(), process_id: 0, thread_id: 0 };
      // SAFETY: every pointer is valid for the call and the strings are NUL-terminated.
      check(unsafe {
         CreateProcessW(
            wide(exe).as_ptr(), command.as_mut_ptr(), ptr::null(), ptr::null(), 0, CREATE_SUSPENDED, ptr::null(),
            wide(dir).as_ptr(), startup.as_ptr().cast(), &raw mut info,
         ) != 0
      })?;
      let queued = queue_load(&info, &wide(dll));
      // SAFETY: both handles belong to the child made above and are closed once.
      unsafe {
         if queued.is_ok() {
            ResumeThread(info.thread);
         } else {
            TerminateProcess(info.process, 1);
         }
         CloseHandle(info.thread);
         CloseHandle(info.process);
      }
      queued
   }

   /// Puts the dll's path in the paused Discord and asks Windows to load it before Discord's own code runs.
   fn queue_load(info: &ProcessInformation, dll: &[u16]) -> io::Result<()> {
      let size = size_of_val(dll);
      // SAFETY: the child is paused and its handle has full access; kernel32 sits at the same address in every process.
      unsafe {
         let there = VirtualAllocEx(info.process, ptr::null(), size, MEM_COMMIT_RESERVE, PAGE_READWRITE);
         check(!there.is_null())?;
         check(WriteProcessMemory(info.process, there, dll.as_ptr().cast(), size, ptr::null_mut()) != 0)?;
         let load = GetProcAddress(GetModuleHandleW(wide("kernel32.dll").as_ptr()), c"LoadLibraryW".as_ptr().cast());
         check(!load.is_null())?;
         check(QueueUserAPC(load, info.thread, there as usize) != 0)
      }
   }
}
