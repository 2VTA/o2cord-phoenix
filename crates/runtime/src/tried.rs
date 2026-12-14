//! o2cord: what the developer tries on this PC before it is given to
//! everybody: badges, nameplates and backgrounds for an account, and the
//! plugins left out of the list. Kept in `debug-o2.json` beside the plugins and
//! never sent anywhere.

use std::sync::{
   LazyLock,
   Mutex,
   PoisonError,
};

use serde_json::{
   Value,
   json,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tried {
   /// `badge`, `nameplate` or `background`.
   pub kind:  String,
   pub user:  String,
   /// A badge's name.
   pub name:  String,
   pub image: String,
   pub on:    bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
   pub tried:  Vec<Tried>,
   /// Plugins by file name that the plugins page leaves out.
   pub hidden: Vec<String>,
   /// The profile frame that was published last.
   pub frame:  String,
}

static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(|| {
   Mutex::new(
      file()
         .and_then(|file| std::fs::read(file).ok())
         .map(|bytes| read(&bytes))
         .unwrap_or_default(),
   )
});

fn file() -> Option<std::path::PathBuf> {
   crate::state().map(|state| state.plugins_dir().with_file_name("debug-o2.json"))
}

fn read(bytes: &[u8]) -> Kept {
   let value: Value = serde_json::from_slice(bytes).unwrap_or_default();
   let text = |value: &Value, name: &str| value[name].as_str().unwrap_or_default().to_owned();
   Kept {
      tried:  value["tried"]
         .as_array()
         .into_iter()
         .flatten()
         .map(|one| {
            Tried {
               kind:  text(one, "kind"),
               user:  text(one, "user"),
               name:  text(one, "name"),
               image: text(one, "image"),
               on:    one["on"] != false,
            }
         })
         .filter(|one| !one.user.is_empty() && one.image.starts_with("https://"))
         .collect(),
      hidden: value["hidden"]
         .as_array()
         .into_iter()
         .flatten()
         .filter_map(|name| name.as_str().map(str::to_owned))
         .collect(),
      frame:  text(&value, "frame"),
   }
}

fn written(kept: &Kept) -> Value {
   json!({
      "tried": kept.tried.iter().map(listed).collect::<Vec<_>>(),
      "hidden": kept.hidden,
      "frame": kept.frame,
   })
}

fn listed(one: &Tried) -> Value {
   json!({ "kind": one.kind, "user": one.user, "name": one.name, "image": one.image, "on": one.on })
}

pub fn kept() -> Kept {
   KEPT.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Changes what is kept and saves it.
pub fn change(edit: impl FnOnce(&mut Kept)) {
   let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
   edit(&mut kept);
   let written = written(&kept).to_string();
   drop(kept);
   if let Some(file) = file()
      && let Err(err) = std::fs::write(&file, written)
   {
      log::warn!("{}: {err}", file.display());
   }
}

/// What is on of `kind`, as JSON for the plugins.
pub fn on(kind: &str) -> String {
   let shown: Vec<Value> = kept()
      .tried
      .iter()
      .filter(|one| one.on && one.kind == kind)
      .map(listed)
      .collect();
   Value::Array(shown).to_string()
}

pub fn is_hidden(plugin: &str) -> bool {
   KEPT
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .hidden
      .iter()
      .any(|name| name == plugin)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn what_is_written_is_read_back() {
      let one = |image: &str| {
         Tried {
            kind:  "badge".to_owned(),
            user:  "719085334989897750".to_owned(),
            name:  "نجمة".to_owned(),
            image: image.to_owned(),
            on:    false,
         }
      };
      let kept = Kept {
         tried:  vec![one("https://o2cord.local/0123456789abcdef.png")],
         hidden: vec!["o2cord-voice".to_owned()],
         frame:  "ink".to_owned(),
      };
      assert_eq!(read(written(&kept).to_string().as_bytes()), kept);
      let strange = Kept {
         tried: vec![one("file:///c:/x.png")],
         ..Kept::default()
      };
      assert_eq!(read(written(&strange).to_string().as_bytes()), Kept::default());
      assert_eq!(read(b"<html>"), Kept::default());
   }
}
