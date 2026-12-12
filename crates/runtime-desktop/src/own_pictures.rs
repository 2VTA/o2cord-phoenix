//! o2cord: pictures from this PC, for anything a plugin dresses up.
//!
//! A picture is kept as a file in o2cord's `pictures` folder, named for what is
//! in it, and goes by `https://o2cord.local/<name>` in plugins. What o2cord
//! draws itself reads the file through the asset loader ([`drawn`]). Discord
//! only fetches its pictures, so for those a small server on this PC answers
//! ([`served`]): it listens on the loopback address alone, under a name nobody
//! else knows, and hands out files of that folder only.

use std::{
   borrow::Cow,
   collections::HashMap,
   fs,
   io::{
      BufRead as _,
      BufReader,
      Write as _,
   },
   net::{
      Ipv4Addr,
      TcpListener,
      TcpStream,
   },
   path::{
      Path,
      PathBuf,
   },
   sync::{
      LazyLock,
      OnceLock,
      PoisonError,
      RwLock,
   },
   time::Duration,
};

const HOST: &str = "https://o2cord.local/";
const ASSET: &str = "o2cord/pictures/";
const KINDS: [&str; 5] = ["jpg", "png", "gif", "webp", "jpeg"];
pub const LARGEST: u64 = 25 * 1024 * 1024;

fn folder() -> Option<PathBuf> {
   phoenix_runtime::state().map(|state| state.plugins_dir().with_file_name("pictures"))
}

/// The file `name` is, for names [`keep`] makes: 16 digits and a kind.
fn file(name: &str) -> Option<PathBuf> {
   let (number, kind) = name.split_once('.')?;
   (number.len() == 16
      && number.bytes().all(|digit| digit.is_ascii_hexdigit())
      && KINDS.contains(&kind))
   .then(|| folder().map(|folder| folder.join(name)))
   .flatten()
}

/// Keeps a picture and returns its address.
pub fn keep(bytes: &[u8]) -> Result<String, String> {
   if bytes.len() as u64 > LARGEST {
      return Err("that picture is over 25 MB".to_owned());
   }
   let kind = match bytes {
      [0xFF, 0xD8, ..] => "jpg",
      [0x89, b'P', b'N', b'G', ..] => "png",
      [b'G', b'I', b'F', b'8', ..] => "gif",
      [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "webp",
      _ => return Err("that file is not a picture".to_owned()),
   };
   let number = bytes.iter().fold(0xCBF2_9CE4_8422_2325_u64, |hash, byte| {
      (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01B3)
   });
   let name = format!("{number:016x}.{kind}");
   let folder = folder().ok_or("o2cord has not started")?;
   let path = folder.join(&name);
   if !path.is_file() {
      fs::create_dir_all(&folder).map_err(|err| err.to_string())?;
      fs::write(path, bytes).map_err(|err| err.to_string())?;
   }
   Ok(format!("{HOST}{name}"))
}

pub fn keep_file(from: &Path) -> Result<String, String> {
   if fs::metadata(from).map_err(|err| err.to_string())?.len() > LARGEST {
      return Err("that picture is over 25 MB".to_owned());
   }
   keep(&fs::read(from).map_err(|err| err.to_string())?)
}

/// What to draw for `url` in an element of ours.
pub fn drawn(url: &str) -> Cow<'_, str> {
   url.strip_prefix(HOST)
      .map_or(Cow::Borrowed(url), |name| Cow::Owned(format!("{ASSET}{name}")))
}

/// The file behind an asset path from [`drawn`].
pub fn asset(path: &str) -> Option<Vec<u8>> {
   fs::read(file(path.strip_prefix(ASSET)?)?).ok()
}

/// Width over height of the picture at `url`, once known.
pub fn shape(url: &str) -> Option<f32> {
   static SHAPES: LazyLock<RwLock<HashMap<String, Option<f32>>>> = LazyLock::new(RwLock::default);
   let Some(name) = url.strip_prefix(HOST) else {
      return phoenix_runtime::pictures::shape(url);
   };
   if let Some(&shape) = SHAPES.read().unwrap_or_else(PoisonError::into_inner).get(name) {
      return shape;
   }
   let shape = file(name)
      .and_then(|file| fs::read(file).ok())
      .and_then(|bytes| phoenix_runtime::pictures::shape_in(&bytes));
   SHAPES
      .write()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(name.to_owned(), shape);
   shape
}

/// Where Discord can fetch the picture at `url`, when it is one of ours.
pub fn served(url: &str) -> Option<String> {
   static SERVER: OnceLock<Option<String>> = OnceLock::new();
   let name = url.strip_prefix(HOST)?;
   file(name)?;
   let at = SERVER
      .get_or_init(|| {
         serve()
            .inspect_err(|err| log::warn!("own pictures: {err}, Discord can't draw them"))
            .ok()
      })
      .as_ref()?;
   Some(format!("{at}{name}"))
}

fn serve() -> std::io::Result<String> {
   use std::hash::{
      BuildHasher as _,
      RandomState,
   };
   let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
   let port = listener.local_addr()?.port();
   let secret = format!(
      "/{:016x}{:016x}/",
      RandomState::new().hash_one(port),
      RandomState::new().hash_one(port)
   );
   let at = format!("http://127.0.0.1:{port}{secret}");
   std::thread::Builder::new()
      .name("o2cord-pictures".to_owned())
      .spawn(move || {
         for stream in listener.incoming().flatten() {
            let secret = secret.clone();
            std::thread::spawn(move || {
               let _ = answer(stream, &secret);
            });
         }
      })?;
   log::info!("own pictures: served on this PC only");
   Ok(at)
}

fn answer(mut stream: TcpStream, secret: &str) -> std::io::Result<()> {
   stream.set_read_timeout(Some(Duration::from_secs(5)))?;
   stream.set_write_timeout(Some(Duration::from_secs(20)))?;
   let mut lines = BufReader::new(stream.try_clone()?).lines();
   let first = lines.next().transpose()?.unwrap_or_default();
   for line in lines.by_ref().take(100) {
      if line?.is_empty() {
         break;
      }
   }
   let name = first
      .strip_prefix("GET ")
      .and_then(|rest| rest.split([' ', '?']).next())
      .and_then(|path| path.strip_prefix(secret))
      .unwrap_or_default();
   let Some(bytes) = file(name).and_then(|file| fs::read(file).ok()) else {
      return stream.write_all(
         b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
      );
   };
   let kind = match name.rsplit('.').next() {
      Some("png") => "png",
      Some("gif") => "gif",
      Some("webp") => "webp",
      _ => "jpeg",
   };
   write!(
      stream,
      "HTTP/1.1 200 OK\r\nContent-Type: image/{kind}\r\nContent-Length: {}\r\nConnection: \
       close\r\n\r\n",
      bytes.len()
   )?;
   stream.write_all(&bytes)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_names_of_ours_are_files() {
      for name in ["../../secret.png", "0123456789abcdef.exe", "0123.png", "0123456789abcdeg.png"] {
         assert_eq!(file(name), None, "{name}");
      }
   }

   #[test]
   fn other_addresses_stay() {
      assert_eq!(drawn("https://example.com/a.png"), "https://example.com/a.png");
      assert_eq!(
         drawn("https://o2cord.local/0123456789abcdef.png"),
         "o2cord/pictures/0123456789abcdef.png"
      );
      assert_eq!(served("https://example.com/a.png"), None);
   }
}
