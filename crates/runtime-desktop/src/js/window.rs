//! o2cord: `phoenix.ui.openWindow`, a plugin's own window drawn with Discord's
//! controls, and the pictures from this PC that go with it.
//!
//! A window is a tree of `{ t, id?, c?, ... }` nodes. Whatever the user does on
//! one goes to `onEvent(id, value)`, and the plugin answers with `update` and a
//! new tree. A node keeps its state (a text box its text) for as long as its
//! `id` is there.

use std::{
   cell::RefCell,
   collections::HashMap,
   rc::Rc,
   sync::{
      Arc,
      atomic::{
         AtomicU64,
         Ordering,
      },
   },
};

use phoenix_runtime::{
   Align,
   ButtonStyle,
   DialogSize,
   PageEvent,
   PageKind,
   PageNode,
   SelectEntry,
   Space,
   TextStyle,
   js::background::{
      Settlement,
      in_background,
   },
};
use rquickjs::{
   CatchResultExt as _,
   Ctx,
   Exception,
   Function,
   Object,
   Value,
   function::Opt,
};
use serde_json::Value as Json;

use super::Desktop;
use crate::{
   modal::{
      self,
      ModalButton,
      ModalSection,
      PageModalSpec,
   },
   own_pictures,
};

static NEXT: AtomicU64 = AtomicU64::new(1);
/// Window ids share the pages' name space in the modal, so they start far off.
const BASE: u64 = 1 << 31;

/// A window that is open.
pub struct Opened<'js> {
   plugin:   String,
   page:     u64,
   on_event: Function<'js>,
   on_close: Option<Function<'js>>,
   names:    Rc<RefCell<Names>>,
}

/// The node keys of one window, by the ids the plugin gave them.
#[derive(Default)]
struct Names {
   keys:  HashMap<String, u32>,
   names: Vec<String>,
}

impl Names {
   fn key(&mut self, name: &str) -> u32 {
      if let Some(&key) = self.keys.get(name) {
         return key;
      }
      self.names.push(name.to_owned());
      let key = u32::try_from(self.names.len()).unwrap_or(u32::MAX);
      self.keys.insert(name.to_owned(), key);
      key
   }
}

fn text(node: &Json, key: &str) -> String {
   node.get(key).and_then(Json::as_str).unwrap_or_default().to_owned()
}

fn on(node: &Json, key: &str) -> bool {
   node.get(key).and_then(Json::as_bool).unwrap_or(false)
}

fn whole(node: &Json, key: &str) -> Option<u32> {
   node.get(key)?.as_u64().and_then(|number| u32::try_from(number).ok())
}

#[expect(clippy::cast_possible_truncation, reason = "a place or a size in a window")]
fn float(node: &Json, key: &str, or: f32) -> f32 {
   node.get(key).and_then(Json::as_f64).map_or(or, |number| number as f32)
}

fn gap(node: &Json) -> Space {
   match whole(node, "gap").unwrap_or(8) {
      0 => Space::None,
      1..=5 => Space::Xs,
      6..=9 => Space::Sm,
      10..=13 => Space::Md,
      14..=19 => Space::Lg,
      _ => Space::Xl,
   }
}

fn align(node: &Json, or: Align) -> Align {
   match node.get("align").and_then(Json::as_str) {
      Some("start") => Align::Start,
      Some("center") => Align::Center,
      Some("end") => Align::End,
      Some("stretch") => Align::Stretch,
      _ => or,
   }
}

fn entries(node: &Json) -> Vec<SelectEntry> {
   entries_of(node, "options")
}

/// `[id, label]` pairs.
fn entries_of(node: &Json, key: &str) -> Vec<SelectEntry> {
   node
      .get(key)
      .and_then(Json::as_array)
      .into_iter()
      .flatten()
      .filter_map(|option| {
         Some(SelectEntry {
            value: option.get(0)?.as_str()?.to_owned(),
            label: option.get(1)?.as_str()?.to_owned(),
         })
      })
      .collect()
}

/// `node` and what is in it. `at` names the ones without an id by their place.
#[expect(clippy::too_many_lines, reason = "one arm per kind of node")]
fn build(node: &Json, at: &str, names: &mut Names) -> Option<PageNode> {
   let color = whole(node, "color");
   let chosen = || node.get("value").and_then(Json::as_str).map(str::to_owned);
   let kind = match node.get("t")?.as_str()? {
      "row" => PageKind::Row {
         gap:   gap(node),
         align: align(node, Align::Center),
         wrap:  on(node, "wrap"),
      },
      "col" => PageKind::Column {
         gap:   gap(node),
         align: align(node, Align::Stretch),
      },
      "text" => PageKind::Text {
         text: text(node, "text"),
         style: match node.get("style").and_then(Json::as_str) {
            Some("heading") => TextStyle::Heading,
            Some("label") => TextStyle::Label,
            Some("muted") => TextStyle::Muted,
            Some(mono @ ("mono" | "mono-bold")) => TextStyle::Mono {
               px:   whole(node, "size").and_then(|px| u8::try_from(px).ok()).unwrap_or(13),
               bold: mono == "mono-bold",
            },
            None if node.get("size").is_some() => TextStyle::Sized {
               px:   whole(node, "size").and_then(|px| u8::try_from(px).ok()).unwrap_or(13),
               bold: on(node, "bold"),
               wrap: on(node, "wrap"),
            },
            _ => TextStyle::Body,
         },
         color,
      },
      "button" => PageKind::Button {
         label:    text(node, "label"),
         icon:     None,
         style:    match node.get("style").and_then(Json::as_str) {
            Some("primary") => ButtonStyle::Primary,
            Some("danger") => ButtonStyle::Danger,
            _ => ButtonStyle::Secondary,
         },
         active:   false,
         disabled: on(node, "disabled"),
      },
      "input" => PageKind::Input {
         text:        text(node, "value"),
         placeholder: text(node, "placeholder"),
         search:      false,
         multiline:   on(node, "multiline"),
         rows:        whole(node, "rows").and_then(|rows| u8::try_from(rows).ok()),
      },
      "scroll" => PageKind::Scroll {
         max_height: whole(node, "height"),
         columns:    whole(node, "columns").and_then(|count| u8::try_from(count).ok()).unwrap_or(1),
      },
      "switch" => PageKind::Toggle {
         label: text(node, "label"),
         on:    on(node, "value"),
      },
      "divider" => PageKind::Divider,
      "select" => PageKind::Select {
         entries:  entries(node),
         selected: chosen(),
      },
      "tabs" => PageKind::Segmented {
         entries:  entries(node),
         selected: chosen(),
      },
      "slider" => PageKind::Slider {
         min:   float(node, "min", 0.0),
         max:   float(node, "max", 100.0),
         step:  float(node, "step", 1.0),
         value: float(node, "value", 0.0),
         marks: Vec::new(),
      },
      "card" => PageKind::Card {
         width: whole(node, "width"),
         height: whole(node, "height"),
         padding: whole(node, "padding").unwrap_or(0),
         gap: gap(node),
         align: align(node, Align::Stretch),
         radius: whole(node, "radius").unwrap_or(0),
         color,
         row: on(node, "row"),
         press: on(node, "press"),
         picked: on(node, "picked"),
         border: whole(node, "border"),
         hover: whole(node, "hover"),
         opens: None,
      },
      "picture" => {
         let url = text(node, "url");
         if !url.starts_with("https://") {
            return None;
         }
         PageKind::Picture {
            url,
            width: whole(node, "width"),
            height: whole(node, "height").unwrap_or(64),
            radius: whole(node, "radius").unwrap_or(0),
            place: node
               .get("zoom")
               .map(|_| [float(node, "zoom", 1.0).clamp(1.0, 4.0), float(node, "x", 50.0), float(node, "y", 50.0)]),
         }
      },
      "ring" => PageKind::Ring {
         width:  whole(node, "width").unwrap_or(64),
         height: whole(node, "height").unwrap_or(64),
         radius: whole(node, "radius").unwrap_or(0),
         inset:  on(node, "inset"),
      },
      "spread" => PageKind::Spread,
      "icon" => PageKind::Glyph {
         svg: text(node, "svg"),
         size: whole(node, "size").unwrap_or(16),
         color,
      },
      "stack" => PageKind::Stack {
         height: whole(node, "height").unwrap_or(64),
      },
      #[expect(clippy::cast_possible_truncation, reason = "a place in a window")]
      "at" => PageKind::At {
         left: float(node, "left", 0.0) as i32,
         top:  float(node, "top", 0.0) as i32,
      },
      kind => {
         log::warn!("openWindow: no node is a {kind}");
         return None;
      },
   };
   let id = node.get("id").and_then(Json::as_str).unwrap_or(at).to_owned();
   let key = names.key(&id);
   let children = node
      .get("c")
      .and_then(Json::as_array)
      .into_iter()
      .flatten()
      .enumerate()
      .filter_map(|(index, child)| build(child, &format!("{at}.{index}"), names))
      .collect();
   Some(PageNode {
      key,
      kind,
      children,
   })
}

/// What the plugin asked to be drawn, as the modal takes it.
fn spec(id: u64, options: &Json, names: &mut Names) -> PageModalSpec {
   let mut sections = Vec::new();
   if let Some(root) = options.get("view").and_then(|view| build(view, "", names)) {
      sections.push(ModalSection::Tree {
         page: BASE + id,
         root,
         on_event: Arc::new(move |event| report(id, &event)),
      });
   }
   if let Some(root) = options.get("header").and_then(|header| build(header, "header", names)) {
      sections.push(ModalSection::Header {
         page: BASE + id,
         root,
         on_event: Arc::new(move |event| report(id, &event)),
      });
   }
   let subtitle = text(options, "subtitle");
   sections.push(ModalSection::Dialog {
      subtitle: (!subtitle.is_empty()).then_some(subtitle),
      size:     match options.get("size").and_then(Json::as_str) {
         Some("small") => DialogSize::Small,
         Some("medium") => DialogSize::Medium,
         _ => DialogSize::Large,
      },
   });
   let art = options.get("art").and_then(|art| {
      let url = text(art, "url");
      (url.starts_with("https://"))
         .then(|| {
            let overlap = whole(art, "overlap").unwrap_or(30);
            Some((url, whole(art, "width")?, whole(art, "height")?, overlap))
         })
         .flatten()
   });
   let avatar = options.get("avatar").and_then(|avatar| {
      let url = text(avatar, "url");
      url.starts_with("https://")
         .then(|| (url, avatar.get("online").and_then(Json::as_bool)))
   });
   if art.is_some() || avatar.is_some() {
      sections.push(ModalSection::Adorn { art, avatar });
   }
   if let Some(place) = options.get("box") {
      sections.push(ModalSection::Box {
         width:  whole(place, "width").unwrap_or(250),
         height: whole(place, "height").unwrap_or(280),
         top:    whole(place, "top").unwrap_or(56),
         color:  whole(place, "color").unwrap_or(0x1E_1F22),
         frame:  place.get("frame").and_then(Json::as_str).map(str::to_owned),
      });
   }
   if let Some(picture) = options.get("picture") {
      let press = |name: &str, names: &mut Names| -> crate::modal::OnPress {
         let key = names.key(name);
         Arc::new(move || report(id, &PageEvent::Pressed(key)))
      };
      let menu = entries_of(picture, "menu")
         .into_iter()
         .map(|entry| (entry.label, press(&entry.value, names)))
         .collect();
      let url = text(picture, "url");
      if url.starts_with("https://") {
         sections.push(ModalSection::Lightbox {
            url,
            shape: (whole(picture, "width").unwrap_or(1), whole(picture, "height").unwrap_or(1)),
            menu,
            on_press: press("picture", names),
         });
      }
   }
   let buttons = options
      .get("footer")
      .and_then(Json::as_array)
      .into_iter()
      .flatten()
      .map(|button| {
         let key = names.key(&text(button, "id"));
         ModalButton {
            label:    text(button, "label"),
            icon:     None,
            size:     None,
            danger:   text(button, "style") == "danger",
            primary:  text(button, "style") == "primary",
            on_press: Arc::new(move || report(id, &PageEvent::Pressed(key))),
         }
      })
      .collect();
   sections.push(ModalSection::Footer(buttons));
   PageModalSpec {
      title: text(options, "title"),
      sections,
      frames: Vec::new(),
   }
}

/// Hands what the user did in window `id` to its plugin.
fn report(id: u64, event: &PageEvent) {
   let Some(engine) = phoenix_runtime::engine() else {
      return;
   };
   engine.with(|ctx| {
      let Some((plugin, on_event, names)) = ctx.userdata::<Desktop<'_>>().and_then(|registry| {
         let windows = registry.windows.borrow();
         let window = windows.get(&id)?;
         Some((
            window.plugin.clone(),
            window.on_event.clone(),
            Rc::clone(&window.names),
         ))
      }) else {
         return;
      };
      let name = |key: u32| {
         let at = usize::try_from(key).ok()?.checked_sub(1)?;
         names.borrow().names.get(at).cloned()
      };
      let told = match event {
         PageEvent::Pressed(key) => {
            name(*key).map(|name| on_event.call::<_, Value<'_>>((name,)))
         },
         PageEvent::Toggled(key, on) => {
            name(*key).map(|name| on_event.call::<_, Value<'_>>((name, *on)))
         },
         PageEvent::Typed(key, text) => {
            name(*key).map(|name| on_event.call::<_, Value<'_>>((name, text.as_str())))
         },
         PageEvent::Dismissed | PageEvent::Dragged { .. } => None,
      };
      if let Some(Err(err)) = told.map(|told| told.catch(&ctx).map(drop)) {
         log::error!("[{plugin}] openWindow onEvent: {err}");
      }
   });
}

/// The user closed window `id`.
fn closed(id: u64) {
   modal::recycle_sliders(BASE + id);
   let Some(engine) = phoenix_runtime::engine() else {
      return;
   };
   engine.with(|ctx| {
      let gone = ctx
         .userdata::<Desktop<'_>>()
         .and_then(|registry| registry.windows.borrow_mut().remove(&id));
      if let Some(window) = gone
         && let Some(on_close) = window.on_close
         && let Err(err) = on_close.call::<_, Value<'_>>(()).catch(&ctx)
      {
         log::error!("[{}] openWindow onClose: {err}", window.plugin);
      }
   });
}

fn read<'js>(ctx: &Ctx<'js>, options: &Object<'js>) -> rquickjs::Result<Json> {
   let json = ctx
      .json_stringify(options.clone())?
      .ok_or_else(|| Exception::throw_type(ctx, "openWindow takes an object"))?
      .to_string()?;
   serde_json::from_str(&json).map_err(|err| Exception::throw_type(ctx, &err.to_string()))
}

fn open<'js>(
   ctx: &Ctx<'js>,
   plugin: &str,
   options: &Object<'js>,
) -> rquickjs::Result<Object<'js>> {
   let id = NEXT.fetch_add(1, Ordering::Relaxed);
   let on_event = options.get::<_, Function<'js>>("onEvent")?;
   let on_close = options.get::<_, Option<Function<'js>>>("onClose")?;
   let names = Rc::new(RefCell::new(Names::default()));
   let spec = spec(id, &read(ctx, options)?, &mut names.borrow_mut());
   let page = modal::open_page_closing(spec, Some(Arc::new(move || closed(id))));
   if let Some(registry) = ctx.userdata::<Desktop<'js>>() {
      registry.windows.borrow_mut().insert(id, Opened {
         plugin: plugin.to_owned(),
         page,
         on_event,
         on_close,
         names: Rc::clone(&names),
      });
   }
   let handle = Object::new(ctx.clone())?;
   handle.set(
      "update",
      Function::new(ctx.clone(), move |ctx: Ctx<'js>, options: Object<'js>| {
         let json = read(&ctx, &options)?;
         let spec = self::spec(id, &json, &mut names.borrow_mut());
         rquickjs::Result::Ok(modal::replace_page(page, spec))
      })?,
   )?;
   handle.set(
      "close",
      Function::new(ctx.clone(), move |ctx: Ctx<'js>| {
         if let Some(registry) = ctx.userdata::<Desktop<'js>>() {
            registry.windows.borrow_mut().remove(&id);
         }
         modal::close_page(page);
         modal::recycle_sliders(BASE + id);
      })?,
   )?;
   Ok(handle)
}

/// Closes the windows `plugin` has open.
pub fn unload(registry: &Desktop<'_>, plugin: &str) {
   registry.windows.borrow_mut().retain(|&id, window| {
      let stays = window.plugin != plugin;
      if !stays {
         modal::close_page(window.page);
         modal::recycle_sliders(BASE + id);
      }
      stays
   });
}

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn from_base64(text: &str) -> Option<Vec<u8>> {
   let mut out = Vec::with_capacity(text.len() / 4 * 3);
   let (mut bits, mut held) = (0u32, 0u32);
   for byte in text.trim_end_matches('=').bytes() {
      let digit = match byte {
         b'A'..=b'Z' => byte - b'A',
         b'a'..=b'z' => byte - b'a' + 26,
         b'0'..=b'9' => byte - b'0' + 52,
         b'+' | b'-' => 62,
         b'/' | b'_' => 63,
         _ => return None,
      };
      bits = bits << 6 | u32::from(digit);
      held += 6;
      if held >= 8 {
         held -= 8;
         out.push(u8::try_from(bits >> held & 0xFF).ok()?);
      }
   }
   Some(out)
}

fn to_base64(bytes: &[u8]) -> String {
   let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
   for three in bytes.chunks(3) {
      let word = three.iter().fold(0u32, |word, &byte| word << 8 | u32::from(byte))
         << (8 * (3 - three.len()));
      for at in 0..4 {
         out.push(if at <= three.len() {
            char::from(DIGITS[(word >> (18 - 6 * at) & 63) as usize])
         } else {
            '='
         });
      }
   }
   out
}

/// Plugins that may be handed to somebody else: not the developer's own, nor those for a few accounts.
fn shareable() -> Vec<phoenix_runtime::PluginInfo> {
   let mut plugins = phoenix_runtime::plugins();
   plugins.retain(|plugin| plugin.name.starts_with("o2cord-") && !plugin.header.private && plugin.header.only.is_empty());
   plugins
}

/// Adds the window and picture functions to `phoenix.ui`.
pub fn bind<'js>(ctx: &Ctx<'js>, plugin: &str, ui: &Object<'js>) -> rquickjs::Result<()> {
   if modal::hooked() {
      let owner = plugin.to_owned();
      ui.set(
         "openWindow",
         Function::new(ctx.clone(), move |ctx: Ctx<'js>, options: Object<'js>| {
            open(&ctx, &owner, &options)
         })?,
      )?;
   }
   #[cfg(windows)]
   {
      let owner = plugin.to_owned();
      ui.set(
         "choosePicture",
         Function::new(ctx.clone(), move |ctx: Ctx<'js>, title: Opt<String>| {
            let title = title.0.unwrap_or_else(|| "Choose a picture".to_owned());
            in_background(&ctx, &owner, move || {
               let kept = crate::server_look::ask(&title)
                  .map(|file| own_pictures::keep_file(&file))
                  .transpose();
               match kept {
                  Ok(address) => Settlement::Json(Ok(address.map(|address| Json::from(address).to_string()))),
                  Err(err) => Settlement::Bool(Err(err)),
               }
            })
         })?,
      )?;
   }
   #[cfg(windows)]
   {
      let owner = plugin.to_owned();
      ui.set(
         "savePicture",
         Function::new(ctx.clone(), move |ctx: Ctx<'js>, data: String, name: String| {
            in_background(&ctx, &owner, move || {
               Settlement::Bool(from_base64(&data).ok_or_else(|| "not base64".to_owned()).and_then(
                  |bytes| {
                     crate::server_look::ask_where(&name).map_or(Ok(false), |file| {
                        std::fs::write(file, bytes)
                           .map(|()| true)
                           .map_err(|err| err.to_string())
                     })
                  },
               ))
            })
         })?,
      )?;
   }
   #[cfg(windows)]
   ui.set(
      "resendVoice",
      Function::new(ctx.clone(), |deafened: bool| crate::gpui_shortcuts::resend_voice(deafened))?,
   )?;
   ui.set(
      "showVoice",
      Function::new(ctx.clone(), |user: String, muted: bool, deafened: bool| {
         crate::voice_flags::show(user.parse().unwrap_or(0), muted, deafened)
      })?,
   )?;
   ui.set(
      "nameColors",
      Function::new(ctx.clone(), |places: Vec<String>, messages: Opt<f64>| {
         use crate::name_colors as colors;
         let places = places.iter().fold(0, |on, place| {
            on | match place.as_str() {
               "voice" => colors::VOICE,
               "headers" => colors::HEADERS,
               "mentions" => colors::MENTIONS,
               "reactors" => colors::REACTORS,
               "polls" => colors::POLLS,
               _ => 0,
            }
         });
         #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped")]
         colors::set(places, messages.0.unwrap_or(0.0).clamp(0.0, 100.0) as u8);
      })?,
   )?;
   ui.set(
      "memberRoles",
      Function::new(ctx.clone(), |guild: String, user: String, roles: Vec<String>| {
         if let (Ok(guild), Ok(user)) = (guild.parse(), user.parse()) {
            let roles = roles.iter().filter_map(|role| role.parse().ok()).collect();
            crate::name_colors::member(guild, user, roles);
         }
      })?,
   )?;
   ui.set(
      "badgeTag",
      Function::new(ctx.clone(), |badge: f64, tag: Option<rquickjs::Object<'_>>| {
         #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a badge's number")]
         let badge = badge as u32;
         let look = tag
            .map(|tag| {
               Ok::<_, rquickjs::Error>(crate::badge_tag::Look {
                  name:  tag.get("name")?,
                  color: tag.get("color")?,
                  icon:  tag.get("icon")?,
               })
            })
            .transpose()?;
         crate::badge_tag::look(badge, look);
         Ok::<_, rquickjs::Error>(())
      })?,
   )?;
   #[cfg(windows)]
   ui.set(
      "appIcon",
      Function::new(ctx.clone(), |address: Option<String>, shape: Opt<String>| {
         crate::o2appicon::apply(address.as_deref(), shape.0.as_deref().unwrap_or("rounded"))
      })?,
   )?;
   // Only o2cord's own PluginShare lists the others and turns them on.
   if plugin == "o2cord-plugin-share" {
      let owner = plugin.to_owned();
      ui.set(
         "plugins",
         Function::new(ctx.clone(), move |ctx: Ctx<'js>, name: Opt<String>, on: Opt<bool>| {
            in_background(&ctx, &owner, move || {
               if let (Some(name), Some(on)) = (name.0, on.0) {
                  if shareable().iter().any(|plugin| plugin.name == name) {
                     phoenix_runtime::set_enabled(&name, on);
                  }
               }
               let list = shareable()
                  .iter()
                  .map(|plugin| {
                     serde_json::json!({
                        "name": plugin.name,
                        "title": plugin.header.title.as_ref().unwrap_or(&plugin.name),
                        "description": plugin.header.description,
                        "on": plugin.state.is_on(),
                        "restart": plugin.header.restart,
                     })
                  })
                  .collect::<Vec<_>>();
               Settlement::Json(Ok(Some(Json::from(list).to_string())))
            })
         })?,
      )?;
   }
   #[cfg(windows)]
   ui.set(
      "windowButtons",
      Function::new(ctx.clone(), |look: Option<String>| {
         let look = look.and_then(|look| serde_json::from_str(&look).ok());
         crate::window_controls::set(look)
      })?,
   )?;
   #[cfg(windows)]
   ui.set(
      "voice",
      Function::new(ctx.clone(), |what: String, value: Opt<String>| {
         crate::o2voice::run(&what, value.0.as_deref().unwrap_or_default())
      })?,
   )?;
   #[cfg(windows)]
   {
      ui.set(
         "music",
         Function::new(ctx.clone(), |action: String, from: Opt<String>, volume: Opt<f64>, repeat: Opt<bool>| {
            crate::o2music::run(
               &action,
               from.0.as_deref().unwrap_or_default(),
               volume.0.unwrap_or(0.5),
               repeat.0.unwrap_or(true),
            )
         })?,
      )?;
      let owner = plugin.to_owned();
      ui.set(
         "chooseText",
         Function::new(ctx.clone(), move |ctx: Ctx<'js>, title: Opt<String>| {
            let title = title.0.unwrap_or_else(|| "Choose a file".to_owned());
            in_background(&ctx, &owner, move || {
               const MOST: u64 = 20 << 20;
               let Some(file) = crate::server_look::ask_for(&title, "JSON\0*.json;*.txt\0\0") else {
                  return Settlement::Json(Ok(None));
               };
               let text = match std::fs::metadata(&file) {
                  Ok(about) if about.len() > MOST => Err("the file is too large".to_owned()),
                  _ => std::fs::read_to_string(&file).map_err(|err| err.to_string()),
               };
               match text {
                  Ok(text) => Settlement::Json(Ok(Some(Json::from(text).to_string()))),
                  Err(err) => Settlement::Bool(Err(err)),
               }
            })
         })?,
      )?;
      let owner = plugin.to_owned();
      ui.set(
         "chooseSound",
         Function::new(ctx.clone(), move |ctx: Ctx<'js>, title: Opt<String>| {
            let title = title.0.unwrap_or_else(|| "Choose a song".to_owned());
            in_background(&ctx, &owner, move || {
               let file = crate::server_look::ask_for(&title, "Sounds\0*.mp3;*.wav;*.ogg;*.m4a;*.aac;*.flac\0\0");
               Settlement::Json(Ok(file.map(|file| Json::from(file.to_string_lossy().into_owned()).to_string())))
            })
         })?,
      )?;
   }
   ui.set(
      "keepPicture",
      Function::new(ctx.clone(), |data: String| {
         let bytes = from_base64(data.split_once(";base64,").map_or("", |(_, data)| data))?;
         own_pictures::keep(&bytes).ok()
      })?,
   )?;
   ui.set(
      "pictureData",
      Function::new(ctx.clone(), |address: String| {
         let bytes = own_pictures::asset(&own_pictures::drawn(&address))?;
         let kind = address.rsplit('.').next()?.replace("jpg", "jpeg");
         Some(format!("data:image/{kind};base64,{}", to_base64(&bytes)))
      })?,
   )
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn pictures_survive_being_text() {
      for length in 0..9u8 {
         let bytes = (0..length).map(|byte| byte.wrapping_mul(83)).collect::<Vec<_>>();
         assert_eq!(from_base64(&to_base64(&bytes)), Some(bytes));
      }
      assert_eq!(to_base64(b"o2cord!"), "bzJjb3JkIQ==");
   }

   #[test]
   fn a_node_keeps_its_key() {
      let view = serde_json::json!({ "t": "col", "c": [
         { "t": "input", "id": "name", "value": "a" },
         { "t": "nonsense" },
         { "t": "card", "id": "pick", "press": true },
      ] });
      let mut names = Names::default();
      let first = build(&view, "", &mut names).unwrap();
      assert_eq!(first.children.len(), 2);
      let again = serde_json::json!({ "t": "col", "c": [{ "t": "card", "id": "pick", "press": true }] });
      let second = build(&again, "", &mut names).unwrap();
      assert_eq!(second.children[0].key, first.children[1].key);
   }
}
