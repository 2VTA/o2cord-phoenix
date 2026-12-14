//! o2cord: keeps Discord from reporting what the user does.
//!
//! Three doors, each closed where it starts, before any plugin runs:
//!
//! 1. Usage events and performance counters leave as `POST /science` and
//!    `POST /metrics/v2` through Discord's API transport. They are answered on
//!    this computer with an empty success, so Discord empties its queue
//!    instead of keeping and retrying the events.
//! 2. Crash reports have a switch of their own in Discord, an environment
//!    variable its helper programs inherit. It is set before Discord reads it.
//! 3. Every name this process looks up goes through `getaddrinfo`. The report
//!    servers' names don't resolve, whatever part of Discord asks.
//!
//! Nothing is kept or sent anywhere: only counters and the names of the
//! servers Discord asked for, in `o2cord.log`.

use std::{
   collections::BTreeSet,
   path::Path,
   sync::{
      Mutex,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicU64,
         Ordering,
      },
   },
};

/// Discord's own switch for crash reports: `crash reports off` in its log.
const CRASH_REPORTS: &str = "DISCORD_DESKTOP_CRASH_REPORTS";

/// Servers that only take reports.
const REPORT_HOSTS: [&str; 6] = [
   "sentry.io",
   "sentry-cdn.com",
   "datadoghq.com",
   "datadoghq.eu",
   "bugsnag.com",
   "datadog.discord.tools",
];

/// Whether the requests and names below are being refused.
static ON: AtomicBool = AtomicBool::new(false);
static EVENTS: AtomicU64 = AtomicU64::new(0);
static LOOKUPS: AtomicU64 = AtomicU64::new(0);
static SEEN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Runs before Discord's own code does.
pub fn early(home: &Path) {
   // A settings file that can't be read keeps the protection on.
   let on = crate::config::read(home).is_none_or(|config| config.no_tracking);
   ON.store(on, Ordering::Release);
   if on {
      // SAFETY: Discord's threads haven't started, so nothing reads the
      // environment meanwhile.
      unsafe { std::env::set_var(CRASH_REPORTS, "0") };
   }
   #[cfg(windows)]
   if let Err(err) = dns::install() {
      log::warn!("no tracking: the name lookups are not watched: {err}");
   }
   log::info!("no tracking: {}", if on { "on" } else { "off, as chosen in the settings" });
}

pub fn set(on: bool) {
   ON.store(on, Ordering::Release);
}

/// What was kept from leaving since Discord started.
pub fn kept() -> (u64, u64) {
   (EVENTS.load(Ordering::Relaxed), LOOKUPS.load(Ordering::Relaxed))
}

/// Whether the API request `method path` only reports on the user.
pub fn refuses(method: &str, path: &str) -> bool {
   if !ON.load(Ordering::Acquire) || !reports(method, path) {
      return false;
   }
   let kept = EVENTS.fetch_add(1, Ordering::Relaxed) + 1;
   if kept == 1 || kept.is_power_of_two() {
      log::info!("no tracking: kept {kept} report(s) from leaving, the last to {path}");
   }
   true
}

fn reports(method: &str, path: &str) -> bool {
   let path = path.split(['?', '#']).next().unwrap_or(path);
   method.eq_ignore_ascii_case("POST")
      && (path == "/science" || path == "/metrics" || path.starts_with("/metrics/"))
}

fn report_host(name: &str) -> bool {
   let name = name.trim_end_matches('.').to_ascii_lowercase();
   REPORT_HOSTS.iter().any(|host| {
      name
         .strip_suffix(host)
         .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
   })
}

/// Whether looking `name` up is refused. Each name is logged once.
fn looked_up(name: &str) -> bool {
   let refused = ON.load(Ordering::Acquire) && report_host(name);
   if refused {
      LOOKUPS.fetch_add(1, Ordering::Relaxed);
   }
   let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
   // Voice servers have names of their own, so the list is capped.
   if seen.len() < 256 && seen.insert(name.to_owned()) {
      log::info!("network: {name}{}", if refused { " (refused)" } else { "" });
   }
   refused
}

#[cfg(windows)]
pub mod dns {
   use std::{
      ffi::{
         CStr,
         c_char,
         c_void,
      },
      panic,
      sync::atomic::{
         AtomicUsize,
         Ordering,
      },
   };

   type GetAddrInfo = unsafe extern "system" fn(
      *const c_char,
      *const c_char,
      *const c_void,
      *mut *mut c_void,
   ) -> i32;

   /// `WSAHOST_NOT_FOUND`, what a name that doesn't exist gives.
   const HOST_NOT_FOUND: i32 = 11001;

   static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

   #[link(name = "kernel32")]
   unsafe extern "system" {
      fn GetModuleHandleW(name: *const u16) -> *const u8;
   }

   unsafe extern "system" fn detour(
      name: *const c_char,
      service: *const c_char,
      hints: *const c_void,
      out: *mut *mut c_void,
   ) -> i32 {
      let refused = !name.is_null()
         && panic::catch_unwind(|| {
            // SAFETY: the caller passes a NUL-terminated name.
            let name = unsafe { CStr::from_ptr(name) };
            name.to_str().is_ok_and(super::looked_up)
         })
         .unwrap_or(false);
      if refused {
         if !out.is_null() {
            // SAFETY: the caller's slot for the result.
            unsafe { out.write(std::ptr::null_mut()) };
         }
         return HOST_NOT_FOUND;
      }
      // SAFETY: `install` stored the slot's own function before the detour
      // could be reached.
      let original: GetAddrInfo =
         unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
      // SAFETY: the caller's own arguments.
      unsafe { original(name, service, hints, out) }
   }

   /// Puts the detour in the slot Discord calls `getaddrinfo` through.
   pub fn install() -> Result<(), String> {
      let slot = import_slot("ws2_32.dll", "getaddrinfo").ok_or("Discord doesn't import it")?;
      // SAFETY: the slot holds the address Windows resolved for it.
      ORIGINAL.store(unsafe { *(slot as *const usize) }, Ordering::Release);
      // SAFETY: an aligned word of the import table; both values take the same
      // arguments.
      unsafe { phoenix_hook::image::swap_words(&[(slot, detour as *const () as usize)]) }
         .map(drop)
         .map_err(|err| err.to_string())
   }

   /// The import table slot of the executable for `function` of `library`.
   pub fn import_slot(library: &str, function: &str) -> Option<usize> {
      // SAFETY: the executable stays mapped, and its headers were checked by
      // Windows when it was loaded.
      unsafe {
         let base = GetModuleHandleW(std::ptr::null());
         if base.is_null() {
            return None;
         }
         let word = |at: usize| base.add(at).cast::<u32>().read_unaligned() as usize;
         let headers = word(0x3C);
         // The optional header of a 64-bit image: the import directory is the
         // second entry of the list at 112.
         let mut entry = word(headers + 24 + 112 + 8);
         if entry == 0 {
            return None;
         }
         loop {
            let (names, name, slots) = (word(entry), word(entry + 12), word(entry + 16));
            if name == 0 {
               return None;
            }
            let found = CStr::from_ptr(base.add(name).cast());
            if names != 0 && found.to_str().is_ok_and(|name| name.eq_ignore_ascii_case(library)) {
               for index in 0.. {
                  let import = base.add(names + index * 8).cast::<u64>().read_unaligned();
                  if import == 0 {
                     break;
                  }
                  // The top bit marks an import by number, which has no name.
                  if import >> 63 == 0 {
                     let import = CStr::from_ptr(base.add(import as usize + 2).cast());
                     if import.to_bytes() == function.as_bytes() {
                        return Some(base as usize + slots + index * 8);
                     }
                  }
               }
            }
            entry += 20;
         }
      }
   }
}

#[cfg(test)]
mod tests {
   use super::{
      report_host,
      reports,
   };

   #[test]
   fn refuses_only_reports() {
      assert!(reports("POST", "/science"));
      assert!(reports("post", "/science?x=1"));
      assert!(reports("POST", "/metrics/v2"));
      for (method, path) in [
         ("GET", "/science"),
         ("POST", "/channels/1/messages"),
         ("POST", "/sciences"),
         ("POST", "/users/@me/metrics"),
         ("PATCH", "/users/@me"),
      ] {
         assert!(!reports(method, path), "{method} {path}");
      }
   }

   #[test]
   fn refuses_only_report_servers() {
      assert!(report_host("o64374.ingest.us.sentry.io"));
      assert!(report_host("SENTRY.IO."));
      for name in [
         "discord.com",
         "gateway.discord.gg",
         "cdn.discordapp.com",
         "notsentry.io",
         "sentry.io.example.com",
         "media.discordapp.net",
      ] {
         assert!(!report_host(name), "{name}");
      }
   }
}
