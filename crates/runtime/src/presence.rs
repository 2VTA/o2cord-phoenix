//! o2cord: a status of the user's own, told to Phoenix the way games tell it.
//!
//! Phoenix listens on a `discord-ipc-<n>` pipe for each signed-in account. Other
//! Discords on the PC do too, so only a pipe this very process serves is used:
//! the first one, or that of the account asked for. Closing the pipe is what
//! takes the status away.

use std::{
   collections::BTreeMap,
   fs::{
      File,
      OpenOptions,
   },
   io::{
      self,
      Read,
      Write,
   },
   os::windows::io::AsRawHandle,
   sync::{
      Condvar,
      Mutex,
      Once,
      PoisonError,
   },
   time::Duration,
};

use serde_json::{
   Value,
   json,
};

/// What to show: the application it is for, the account (empty: the first) and
/// the activity as `SET_ACTIVITY` takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Presence {
   pub application: String,
   pub account:     String,
   pub activity:    Value,
}

/// One status per plugin: each is told on a pipe of its own.
static WANTED: Mutex<BTreeMap<String, Presence>> = Mutex::new(BTreeMap::new());
static CHANGED: Condvar = Condvar::new();
static START: Once = Once::new();

/// How often a lost or not yet opened pipe is looked for.
const LOOK: Duration = Duration::from_secs(5);
const HANDSHAKE: u32 = 0;
const FRAME: u32 = 1;
const CLOSE: u32 = 2;
const PING: u32 = 3;
const PONG: u32 = 4;
/// More than any answer is.
const LARGEST: u32 = 1024 * 1024;

/// Shows `presence` as `owner`'s status, or takes that one away.
pub fn set(owner: &str, presence: Option<Presence>) {
   {
      let mut wanted = WANTED.lock().unwrap_or_else(PoisonError::into_inner);
      match presence {
         Some(presence) => wanted.insert(owner.to_owned(), presence),
         None => wanted.remove(owner),
      };
   }
   CHANGED.notify_all();
   START.call_once(|| {
      let spawned = std::thread::Builder::new()
         .name("o2cord presence".to_owned())
         .spawn(run);
      if let Err(err) = spawned {
         log::warn!("presence: {err}");
      }
   });
}

fn run() {
   let mut pipes: BTreeMap<String, (File, Presence)> = BTreeMap::new();
   let mut told = false;
   loop {
      let wanted = WANTED.lock().unwrap_or_else(PoisonError::into_inner).clone();
      pipes.retain(|owner, (file, shown)| {
         wanted.get(owner).is_some_and(|wanted| {
            wanted.application == shown.application && wanted.account == shown.account
         }) && is_open(file)
      });
      for (owner, wanted) in &wanted {
         let tried = match pipes.get_mut(owner) {
            Some((_, shown)) if shown == wanted => Ok(()),
            Some((file, shown)) => {
               shown.clone_from(wanted);
               show(file, &wanted.activity)
            },
            None => {
               connect(&wanted.application, &wanted.account).and_then(|mut file| {
                  show(&mut file, &wanted.activity)?;
                  pipes.insert(owner.clone(), (file, wanted.clone()));
                  Ok(())
               })
            },
         };
         match tried {
            Ok(()) => told = false,
            Err(err) => {
               pipes.remove(owner);
               if !told {
                  log::warn!("presence: {err}");
                  told = true;
               }
            },
         }
      }
      let guard = WANTED.lock().unwrap_or_else(PoisonError::into_inner);
      if *guard == wanted {
         // Nothing wanted: nothing to look after until something is.
         if wanted.is_empty() && pipes.is_empty() {
            drop(CHANGED.wait(guard));
         } else {
            drop(CHANGED.wait_timeout(guard, LOOK));
         }
      }
   }
}

fn connect(application: &str, account: &str) -> io::Result<File> {
   let mut last = io::Error::other("Discord is not listening yet");
   for number in 0..10 {
      let Ok(mut file) = OpenOptions::new()
         .read(true)
         .write(true)
         .open(format!(r"\\.\pipe\discord-ipc-{number}"))
      else {
         continue;
      };
      if server(&file) != Some(std::process::id()) {
         continue;
      }
      match hello(&mut file, application) {
         Ok(user) if account.is_empty() || user == account => {
            log::info!("presence: on discord-ipc-{number}");
            return Ok(file);
         },
         Ok(_) => last = io::Error::other("the account is not signed in here"),
         Err(err) => last = err,
      }
   }
   Err(last)
}

/// Says which application this is, and gives the account that answers.
fn hello(pipe: &mut (impl Read + Write), application: &str) -> io::Result<String> {
   send(pipe, HANDSHAKE, &json!({ "v": 1, "client_id": application }))?;
   let answer = answer(pipe, |answer| answer["evt"] == "READY")?;
   Ok(answer["data"]["user"]["id"].as_str().unwrap_or_default().to_owned())
}

fn show(pipe: &mut (impl Read + Write), activity: &Value) -> io::Result<()> {
   let args = json!({ "pid": std::process::id(), "activity": activity });
   send(pipe, FRAME, &json!({ "cmd": "SET_ACTIVITY", "args": args, "nonce": "o2cord" }))?;
   let answer = answer(pipe, |answer| answer["nonce"] == "o2cord")?;
   if answer["evt"] == "ERROR" {
      // Said once: asking again would only be refused again.
      log::warn!("presence: refused: {}", answer["data"]["message"]);
   } else {
      log::info!("presence: shown");
   }
   Ok(())
}

fn send(pipe: &mut impl Write, op: u32, body: &Value) -> io::Result<()> {
   let body = body.to_string();
   let length = u32::try_from(body.len()).map_err(io::Error::other)?;
   let mut frame = Vec::with_capacity(body.len() + 8);
   frame.extend(op.to_le_bytes());
   frame.extend(length.to_le_bytes());
   frame.extend(body.as_bytes());
   pipe.write_all(&frame)
}

/// The next answer `is` takes, replying to what must be replied to before it.
fn answer(pipe: &mut (impl Read + Write), is: impl Fn(&Value) -> bool) -> io::Result<Value> {
   for _ in 0..64 {
      let mut head = [0; 8];
      pipe.read_exact(&mut head)?;
      let [op, length] = [0, 4].map(|at| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]));
      if length > LARGEST {
         return Err(io::Error::other("an answer too large"));
      }
      let mut body = vec![0; length as usize];
      pipe.read_exact(&mut body)?;
      let body = serde_json::from_slice::<Value>(&body).unwrap_or_default();
      match op {
         CLOSE => return Err(io::Error::other(format!("closed: {}", body["message"]))),
         PING => send(pipe, PONG, &body)?,
         FRAME if is(&body) => return Ok(body),
         _ => {},
      }
   }
   Err(io::Error::other("no answer"))
}

#[link(name = "kernel32")]
unsafe extern "system" {
   fn GetNamedPipeServerProcessId(pipe: *mut std::ffi::c_void, process: *mut u32) -> i32;
   fn PeekNamedPipe(
      pipe: *mut std::ffi::c_void,
      buffer: *mut std::ffi::c_void,
      size: u32,
      read: *mut u32,
      available: *mut u32,
      left: *mut u32,
   ) -> i32;
}

fn server(pipe: &File) -> Option<u32> {
   let mut process = 0;
   // SAFETY: an open handle, and a place for the answer.
   (unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &raw mut process) } != 0)
      .then_some(process)
}

fn is_open(pipe: &File) -> bool {
   let none = std::ptr::null_mut;
   // SAFETY: an open handle; every output may be left out.
   unsafe { PeekNamedPipe(pipe.as_raw_handle(), none(), 0, none().cast(), none().cast(), none().cast()) != 0 }
}

#[cfg(test)]
mod tests {
   use super::*;

   /// Answers from `said`, and keeps what was sent.
   struct Discord {
      said: io::Cursor<Vec<u8>>,
      sent: Vec<u8>,
   }

   impl Read for Discord {
      fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
         self.said.read(to)
      }
   }

   impl Write for Discord {
      fn write(&mut self, from: &[u8]) -> io::Result<usize> {
         self.sent.write(from)
      }

      fn flush(&mut self) -> io::Result<()> {
         Ok(())
      }
   }

   fn discord(said: &[(u32, Value)]) -> Discord {
      let mut bytes = Vec::new();
      for (op, body) in said {
         send(&mut bytes, *op, body).expect("in memory");
      }
      Discord {
         said: io::Cursor::new(bytes),
         sent: Vec::new(),
      }
   }

   fn sent(discord: &Discord) -> Vec<(u32, Value)> {
      let mut rest = &discord.sent[..];
      let mut all = Vec::new();
      while !rest.is_empty() {
         let word = |at: usize| u32::from_le_bytes(rest[at..at + 4].try_into().expect("four"));
         let end = 8 + word(4) as usize;
         all.push((word(0), serde_json::from_slice(&rest[8..end]).expect("json")));
         rest = &rest[end..];
      }
      all
   }

   #[test]
   fn a_status_is_told_as_games_tell_it() {
      let mut pipe = discord(&[
         (PING, json!({ "a": 1 })),
         (FRAME, json!({ "cmd": "DISPATCH", "evt": "READY", "data": { "user": { "id": "7" } } })),
         (FRAME, json!({ "cmd": "SET_ACTIVITY", "evt": null, "nonce": "o2cord" })),
      ]);
      assert_eq!(hello(&mut pipe, "42").expect("ready"), "7");
      show(&mut pipe, &json!({ "details": "hi" })).expect("shown");
      let sent = sent(&pipe);
      assert_eq!(sent[0], (HANDSHAKE, json!({ "v": 1, "client_id": "42" })));
      assert_eq!(sent[1], (PONG, json!({ "a": 1 })));
      assert_eq!(sent[2].1["args"]["activity"]["details"], "hi");
   }

   #[test]
   fn an_application_discord_does_not_know_is_an_error() {
      let mut pipe = discord(&[(CLOSE, json!({ "code": 4000, "message": "Invalid Client ID" }))]);
      let err = hello(&mut pipe, "1").expect_err("closed");
      assert!(err.to_string().contains("Invalid Client ID"), "{err}");
   }
}
