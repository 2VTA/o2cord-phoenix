//! o2cord: the color of somebody's role on their name where Discord leaves it
//! out, for the `RoleColorEverywhere` plugin.
//!
//! Places with a person get the color of their highest role that has one, the
//! way Discord picks it in chat: voice channels, mentions, who reacted and who
//! voted. The role over a group in the member list gets the role's own.
//!
//! The roles come from Phoenix's cache, and for people it has not kept from
//! what the plugin read off the gateway ([`member`]). They are read on a thread
//! of their own: a name drawn before its color is known is drawn again after.

use std::{
   cell::Cell,
   collections::{
      HashMap,
      HashSet,
   },
   path::Path,
   sync::{
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
      RwLock,
      atomic::{
         AtomicU8,
         Ordering,
      },
      mpsc,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::store;
use phoenix_sigs::locate::name_colors;

use crate::redraw::Target;

/// `color(out, div, rgba) -> out`.
type ColorFn = unsafe extern "C" fn(usize, usize, u32) -> usize;
/// `name(out, div, env) -> out`.
type NameFn = unsafe extern "C" fn(usize, usize, *const *const u8) -> usize;
/// `leaf(out, id, div, &props, &key) -> out`.
type LeafFn = unsafe extern "C" fn(usize, usize, usize, usize, *mut Key) -> usize;
/// `header(group, its length, ..)`, with room for an argument or two more.
type HeaderFn = unsafe extern "C" fn(
   *const u8,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
) -> usize;
/// `color(element, rgba) -> element`.
type ElementFn = unsafe extern "C" fn(usize, u32) -> usize;
/// `style(out, &text, at) -> out`.
type StyleFn = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;
/// `user(users, &id) -> &user`.
type UserFn = unsafe extern "C" fn(usize, *const u64) -> usize;
/// `text(size, color, rgba, text, its length, _) -> element`.
type TextFn = unsafe extern "C" fn(usize, u32, u32, usize, usize, usize) -> usize;

/// The most arguments [`HeaderFn`] forwards.
const HEADER_ARGS: usize = 14;

/// What the name of somebody in a voice channel is drawn again for.
#[repr(C)]
struct Key {
   in_guild: u64,
   guild:    u64,
   _rest:    [u8; 0x38],
   user:     u64,
   rgba:     u32,
}

const _: () = {
   assert!(std::mem::offset_of!(Key, user) == 0x48);
   assert!(std::mem::offset_of!(Key, rgba) == 0x50);
};

/// The places, each a bit of [`ON`].
pub const VOICE: u8 = 1;
pub const HEADERS: u8 = 2;
pub const MENTIONS: u8 = 4;
pub const REACTORS: u8 = 8;
pub const POLLS: u8 = 16;

/// The places that are on.
static ON: AtomicU8 = AtomicU8::new(0);

static COLOR: OnceLock<ColorFn> = OnceLock::new();
static NAME: OnceLock<NameFn> = OnceLock::new();
static LEAF: OnceLock<LeafFn> = OnceLock::new();
static HEADER: OnceLock<HeaderFn> = OnceLock::new();
static ELEMENT: OnceLock<ElementFn> = OnceLock::new();
static STYLE: OnceLock<StyleFn> = OnceLock::new();
static USER: OnceLock<UserFn> = OnceLock::new();
static TEXT: OnceLock<TextFn> = OnceLock::new();

thread_local! {
   /// The color of the group header being drawn, or 0.
   static GROUP: Cell<u32> = const { Cell::new(0) };
   /// Whose row is being drawn, or 0.
   static ROW: Cell<u64> = const { Cell::new(0) };
}

fn on(place: u8) -> bool {
   ON.load(Ordering::Relaxed) & place != 0
}

/// How much of the color of its author's role the text of a message gets, of
/// 255.
static MESSAGES: AtomicU8 = AtomicU8::new(0);

/// Colors the names in `places`, and in no other, and the text of messages by
/// `messages` in a hundred.
pub fn set(places: u8, messages: u8) {
   #[expect(clippy::cast_possible_truncation, reason = "at most 255")]
   let share = (u32::from(messages.min(100)) * 255 / 100) as u8;
   let before = (ON.swap(places, Ordering::AcqRel), MESSAGES.swap(share, Ordering::AcqRel));
   if before != (places, share) {
      redraw();
   }
}

/// The color the text of `message` gets some of, `0xAARRGGBB` with how much.
pub fn message(message: u64) -> Option<u32> {
   let share = MESSAGES.load(Ordering::Relaxed);
   if share == 0 {
      return None;
   }
   let author = crate::headers::author_of(message)?;
   Some(u32::from(share) << 24 | rgba_here(author)? >> 8)
}

fn redraw() {
   crate::redraw::invalidate_or_fallback(&[Target::Channels, Target::Members, Target::Messages]);
   crate::modal::force_redraw();
}

// What is known.

/// How long a color is taken as it is before it is read again.
const FRESH: Duration = Duration::from_secs(60);
/// How long one that could not be read is.
const RETRY: Duration = Duration::from_secs(15);
/// How many are kept before all are read again.
const MOST: usize = 20_000;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Want {
   /// Somebody's color in a server.
   Person(u64, u64),
   /// A role's.
   Role(u64),
   /// The server a channel is in, instead of a color.
   Place(u64),
}

#[derive(Clone, Copy)]
struct Known {
   /// `0xRRGGBB`, or the server, and 0 for none.
   value: u64,
   until: Instant,
}

static KNOWN: LazyLock<RwLock<HashMap<Want, Known>>> = LazyLock::new(RwLock::default);
static ASKED: LazyLock<Mutex<HashSet<Want>>> = LazyLock::new(Mutex::default);
static WORKER: OnceLock<mpsc::Sender<Want>> = OnceLock::new();
/// The roles of people the gateway named, by server and person.
static MEMBERS: LazyLock<RwLock<HashMap<(u64, u64), Vec<u64>>>> = LazyLock::new(RwLock::default);

/// What `want` is, 0 while it is not known, when it is read.
fn known(want: Want) -> u64 {
   let found = KNOWN
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .get(&want)
      .copied();
   if found.is_none_or(|found| found.until <= Instant::now())
      && ASKED
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .insert(want)
   {
      let _ = WORKER.get_or_init(start).send(want);
   }
   found.map_or(0, |found| found.value)
}

fn start() -> mpsc::Sender<Want> {
   let (sender, wants) = mpsc::channel::<Want>();
   let _ = std::thread::Builder::new()
      .name("o2cord-name-colors".to_owned())
      .spawn(move || {
         let mut roles = HashMap::new();
         while let Ok(first) = wants.recv() {
            // The rest of what the same frame asks for.
            std::thread::sleep(Duration::from_millis(30));
            let mut batch = vec![first];
            batch.extend(wants.try_iter());
            if read(&batch, &mut roles) {
               redraw();
            }
         }
      });
   sender
}

/// The roles of a server, and when they were read.
struct Roles {
   /// `(place in the list, 0xRRGGBB)` by role.
   by_id: HashMap<u64, (i64, u32)>,
   read:  Instant,
}

#[derive(serde::Deserialize)]
struct Guild {
   #[serde(default)]
   roles: Vec<Role>,
}

#[derive(serde::Deserialize)]
struct Role {
   id:       String,
   #[serde(default)]
   color:    u32,
   #[serde(default)]
   position: i64,
   colors:   Option<Colors>,
}

#[derive(serde::Deserialize)]
struct Colors {
   #[serde(default)]
   primary_color: u32,
}

#[derive(serde::Deserialize)]
struct Member {
   #[serde(default)]
   roles: Vec<String>,
}

/// Reads all of `batch`, and says whether anything came out differently.
fn read(batch: &[Want], roles: &mut HashMap<u64, Roles>) -> bool {
   let database =
      phoenix_runtime::state().and_then(|state| store::database(&state.files_dir()).ok());
   let mut changed = false;
   for &want in batch {
      let found = database.as_deref().and_then(|database| {
         match want {
            Want::Person(guild, user) => person(database, roles, guild, user),
            Want::Role(role) => role_color(database, roles, role),
            Want::Place(channel) => {
               Some(phoenix_runtime::markup::channel_guild(database, channel).unwrap_or(0))
            },
         }
      });
      let known = Known {
         value: found.unwrap_or(0),
         until: Instant::now() + if found.is_some() { FRESH } else { RETRY },
      };
      let mut all = KNOWN.write().unwrap_or_else(PoisonError::into_inner);
      if all.len() >= MOST {
         all.clear();
      }
      let before = all.insert(want, known).map_or(0, |before| before.value);
      drop(all);
      changed |= before != known.value;
      ASKED
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .remove(&want);
   }
   changed
}

/// The text of the one value `sql` gives.
fn text(database: &Path, sql: &str, arg: String) -> Option<String> {
   Some(
      store::query(database, sql, &[arg])
         .ok()?
         .first("v")?
         .text()?
         .to_owned(),
   )
}

fn roles_of<'a>(
   database: &Path,
   roles: &'a mut HashMap<u64, Roles>,
   guild: u64,
) -> Option<&'a Roles> {
   if roles.get(&guild).is_none_or(|known| known.read.elapsed() >= FRESH) {
      let raw = text(
         database,
         "SELECT CAST(v AS TEXT) AS v FROM guilds WHERE k = ?",
         guild_key(database, guild)?,
      )?;
      let by_id = serde_json::from_str::<Guild>(&raw)
         .ok()?
         .roles
         .into_iter()
         .filter_map(|role| {
            let color = role
               .colors
               .map_or(0, |colors| colors.primary_color)
               .max(role.color);
            Some((role.id.parse().ok()?, (role.position, color & 0xFF_FFFF)))
         })
         .collect();
      roles.insert(
         guild,
         Roles {
            by_id,
            read: Instant::now(),
         },
      );
   }
   roles.get(&guild)
}

/// The key a server is kept under, its number alone or filled up with zeros.
fn guild_key(database: &Path, guild: u64) -> Option<String> {
   store::query(
      database,
      "SELECT k AS v FROM guilds WHERE k IN (?, ?)",
      &[guild.to_string(), format!("{guild:0>20}")],
   )
   .ok()?
   .first("v")?
   .text()
   .map(str::to_owned)
}

fn person(
   database: &Path,
   roles: &mut HashMap<u64, Roles>,
   guild: u64,
   user: u64,
) -> Option<u64> {
   let heard = MEMBERS
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .get(&(guild, user))
      .cloned();
   let theirs = heard.or_else(|| {
      let raw = text(
         database,
         "SELECT CAST(v AS TEXT) AS v FROM members WHERE k = ?",
         format!("{guild:0>20}:{user:0>20}"),
      )?;
      Some(
         serde_json::from_str::<Member>(&raw)
            .ok()?
            .roles
            .iter()
            .filter_map(|role| role.parse().ok())
            .collect(),
      )
   });
   let Some(theirs) = theirs else {
      log::debug!("name colors: the roles of {user} in {guild} are not known");
      return None;
   };
   let roles = roles_of(database, roles, guild)?;
   Some(highest(&roles.by_id, &theirs).into())
}

/// The color of the highest of `theirs` that has one, the older one of two at
/// the same place, as Discord has it.
fn highest(roles: &HashMap<u64, (i64, u32)>, theirs: &[u64]) -> u32 {
   theirs
      .iter()
      .filter_map(|id| roles.get(id).map(|&(position, color)| (position, *id, color)))
      .filter(|&(.., color)| color != 0)
      .max_by_key(|&(position, id, _)| (position, std::cmp::Reverse(id)))
      .map_or(0, |(.., color)| color)
}

fn role_color(database: &Path, roles: &mut HashMap<u64, Roles>, role: u64) -> Option<u64> {
   let key = text(
      database,
      "SELECT k AS v FROM guilds WHERE instr(CAST(v AS TEXT), ?) > 0 LIMIT 1",
      format!("\"id\":\"{role}\""),
   )?;
   let roles = roles_of(database, roles, key.parse().ok()?)?;
   roles.by_id.get(&role).map(|&(_, color)| color.into())
}

/// The roles `user` has in `guild`, from the gateway.
pub fn member(guild: u64, user: u64, theirs: Vec<u64>) {
   let mut members = MEMBERS.write().unwrap_or_else(PoisonError::into_inner);
   if members.len() >= MOST {
      members.clear();
   }
   if members.insert((guild, user), theirs.clone()).as_ref() == Some(&theirs) {
      return;
   }
   drop(members);
   // Read again the next time it is drawn.
   if let Some(known) = KNOWN
      .write()
      .unwrap_or_else(PoisonError::into_inner)
      .get_mut(&Want::Person(guild, user))
   {
      known.until = Instant::now();
   }
}

/// `0xRRGGBBAA` of somebody in `guild`.
fn rgba_in(guild: u64, user: u64) -> Option<u32> {
   if guild == 0 || user == 0 {
      return None;
   }
   solid(known(Want::Person(guild, user)))
}

/// The same in the server on screen.
fn rgba_here(user: u64) -> Option<u32> {
   let channel = crate::composer::input::drawn_channel()?;
   rgba_in(known(Want::Place(channel)), user)
}

fn solid(color: u64) -> Option<u32> {
   u32::try_from(color)
      .ok()
      .filter(|&color| color != 0)
      .map(|color| color << 8 | 0xFF)
}

// The places.

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   // All are found before any is hooked, as some are found by how others start.
   let voice = crate::located::get("name_colors::voice", || name_colors::voice(ix));
   let header = crate::located::get("name_colors::header", || name_colors::header(ix));
   let style = crate::located::get("name_colors::mention_style", || name_colors::mention_style(ix));
   let lists = crate::located::get("name_colors::lists", || name_colors::lists(ix));
   report("voice names", voice.and_then(|found| install_voice(image, found)));
   report("member list roles", header.and_then(|found| install_header(image, found)));
   report(
      "mentions",
      style.and_then(|found| {
         // SAFETY: the detour takes the original's arguments, before any
         // thread of Discord's runs it.
         hook(&STYLE, unsafe { image.hook_entry(found, style_detour as *const () as usize) })
      }),
   );
   report("reactions and polls", lists.and_then(|found| install_lists(image, found)));
}

fn report(place: &str, hooked: Result<(), String>) {
   match hooked {
      Ok(()) => log::info!("name colors: hooked {place}"),
      Err(err) => log::warn!("name colors: {place}: {err}"),
   }
}

/// Keeps the original a hook gave as the function it is.
fn hook<F: Copy>(
   place: &OnceLock<F>,
   hooked: Result<usize, phoenix_hook::Error>,
) -> Result<(), String> {
   const { assert!(size_of::<F>() == size_of::<usize>()) }
   let original = hooked.map_err(|err| err.to_string())?;
   // SAFETY: a function pointer of the original's signature, which each caller
   // names.
   let _ = place.set(unsafe { std::mem::transmute_copy::<usize, F>(&original) });
   Ok(())
}

fn install_voice(image: &Image<'static>, found: name_colors::Voice) -> Result<(), String> {
   // SAFETY: as in `install`, and `color` is the function `name` calls.
   unsafe {
      let _ = COLOR.set(std::mem::transmute::<usize, ColorFn>(found.color));
      hook(&LEAF, image.hook_entry(found.leaf, leaf_detour as *const () as usize))?;
      hook(&NAME, image.hook_entry(found.name, name_detour as *const () as usize))
   }
}

fn install_header(image: &Image<'static>, found: name_colors::Header) -> Result<(), String> {
   if found.args > HEADER_ARGS {
      return Err(format!("a header takes {} arguments", found.args));
   }
   // SAFETY: as in `install`.
   unsafe {
      hook(
         &ELEMENT,
         image.hook_call(found.color, &[], element_detour as *const () as usize),
      )?;
      hook(&HEADER, image.hook_entry(found.func, header_detour as *const () as usize))
   }
}

fn install_lists(
   image: &Image<'static>,
   (reactors, voters): (name_colors::List, name_colors::List),
) -> Result<(), String> {
   // SAFETY: as in `install`. Both lists call the same two functions.
   unsafe {
      for (list, text) in [
         (reactors, reactor_detour as *const () as usize),
         (voters, voter_detour as *const () as usize),
      ] {
         hook(&USER, image.hook_call(list.user, &[], user_detour as *const () as usize))?;
         hook(&TEXT, image.hook_call(list.name, &[], text))?;
      }
   }
   Ok(())
}

/// The box around the name of somebody in a voice channel. What comes with it,
/// `env[1]`, is the name's color in the row's own frame, where the server and
/// the person follow.
unsafe extern "C" fn name_detour(out: usize, div: usize, env: *const *const u8) -> usize {
   let original = NAME.get().expect("set before the hook runs");
   if on(VOICE)
      && let Some(color) = COLOR.get()
   {
      // SAFETY: the row's live frame, read where the row itself put them.
      let person = unsafe {
         let frame = env.add(1).read();
         let at = |offset: usize| frame.add(offset).cast::<u64>().read_unaligned();
         (at(0x18) == 1).then(|| (at(0x20), at(0x30)))
      };
      if let Some(rgba) = person.and_then(|(guild, user)| rgba_in(guild, user)) {
         // SAFETY: what the original does with the color Discord picked.
         return unsafe { color(out, div, rgba) };
      }
   }
   // SAFETY: the original's own arguments.
   unsafe { original(out, div, env) }
}

/// The name itself, kept from frame to frame until its key changes.
unsafe extern "C" fn leaf_detour(
   out: usize,
   id: usize,
   div: usize,
   props: usize,
   key: *mut Key,
) -> usize {
   let original = LEAF.get().expect("set before the hook runs");
   if on(VOICE) {
      // SAFETY: the key is the row's own, which it gives away here.
      unsafe {
         if (*key).in_guild == 1
            && let Some(rgba) = rgba_in((*key).guild, (*key).user)
         {
            (*key).rgba = rgba;
         }
      }
   }
   // SAFETY: the original's own arguments.
   unsafe { original(out, id, div, props, key) }
}

#[expect(clippy::too_many_arguments, reason = "the original's")]
unsafe extern "C" fn header_detour(
   group: *const u8,
   length: usize,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
   a8: usize,
   a9: usize,
   a10: usize,
   a11: usize,
   a12: usize,
   a13: usize,
) -> usize {
   let original = HEADER.get().expect("set before the hook runs");
   let mut rgba = 0;
   if on(HEADERS) && !group.is_null() && (15..=20).contains(&length) {
      // SAFETY: the group's name, a live `&str`.
      let group = unsafe { std::slice::from_raw_parts(group, length) };
      if let Some(role) = std::str::from_utf8(group).ok().and_then(|id| id.parse().ok()) {
         rgba = solid(known(Want::Role(role))).unwrap_or(0);
      }
   }
   GROUP.set(rgba);
   // SAFETY: the original's own arguments, the last ones at most unused words
   // of its caller's frame.
   let element = unsafe {
      original(
         group, length, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12, a13,
      )
   };
   GROUP.set(0);
   element
}

unsafe extern "C" fn element_detour(element: usize, rgba: u32) -> usize {
   let original = ELEMENT.get().expect("set before the hook runs");
   let group = GROUP.get();
   // SAFETY: the original's own arguments, the color aside.
   unsafe { original(element, if group == 0 { rgba } else { group }) }
}

/// A run's style has its mention here: -1 for none, [`ROLE`] for a role, with
/// its `0xRRGGBB` at [`MENTION_COLOR`], and [`PLAIN`] for the rest.
const MENTION: usize = 0x28;
const MENTION_COLOR: usize = MENTION + 0x14;
const ROLE: i32 = 0;
const PLAIN: i32 = 2;
/// What is under a stretch of a text, in a list the text has here: where it
/// starts and ends, what it is, [`PERSON`] with their number, and more.
const LINKS: usize = 0x38;
const LINK: usize = 0x50;
const PERSON: u64 = 6;

unsafe extern "C" fn style_detour(out: *mut u8, text: *const u8, at: usize) -> *mut u8 {
   let original = STYLE.get().expect("set before the hook runs");
   // SAFETY: the original's own arguments.
   let style = unsafe { original(out, text, at) };
   if on(MENTIONS) {
      // SAFETY: a style the original just wrote, and the live text it is of.
      unsafe {
         let mention = style.add(MENTION).cast::<i32>();
         if mention.read_unaligned() == PLAIN
            && let Some(user) = person_at(text, at)
            && let Some(rgba) = rgba_here(user)
         {
            mention.write_unaligned(ROLE);
            style.add(MENTION_COLOR).cast::<u32>().write_unaligned(rgba >> 8);
         }
      }
   }
   style
}

/// Whose mention `text` has at `at`.
///
/// # Safety
///
/// `text` is the live text a style is read of.
unsafe fn person_at(text: *const u8, at: usize) -> Option<u64> {
   // SAFETY: the list of links of the live text, and as many as it says.
   unsafe {
      let links = text.add(LINKS).cast::<*const u8>().read_unaligned();
      let count = text.add(LINKS + 8).cast::<usize>().read_unaligned();
      (0..count).find_map(|n| {
         let [start, end, kind, id] = links.add(n * LINK).cast::<[u64; 4]>().read_unaligned();
         ((start..end).contains(&(at as u64)) && kind == PERSON).then_some(id)
      })
   }
}

unsafe extern "C" fn user_detour(users: usize, id: *const u64) -> usize {
   let original = USER.get().expect("set before the hook runs");
   // SAFETY: the number of the person the row is of.
   ROW.set(unsafe { id.read_unaligned() });
   // SAFETY: the original's own arguments.
   unsafe { original(users, id) }
}

/// The `color` of [`TextFn`] that means the one that comes with it.
const OWN: u32 = 10;

unsafe fn row_text(
   place: u8,
   size: usize,
   color: u32,
   rgba: u32,
   text: usize,
   length: usize,
   last: usize,
) -> usize {
   let original = TEXT.get().expect("set before the hook runs");
   let user = ROW.replace(0);
   let (color, rgba) = on(place)
      .then(|| rgba_here(user))
      .flatten()
      .map_or((color, rgba), |rgba| (OWN, rgba));
   // SAFETY: the original's own arguments, the color aside.
   unsafe { original(size, color, rgba, text, length, last) }
}

unsafe extern "C" fn reactor_detour(
   size: usize,
   color: u32,
   rgba: u32,
   text: usize,
   length: usize,
   last: usize,
) -> usize {
   // SAFETY: the original's own arguments.
   unsafe { row_text(REACTORS, size, color, rgba, text, length, last) }
}

unsafe extern "C" fn voter_detour(
   size: usize,
   color: u32,
   rgba: u32,
   text: usize,
   length: usize,
   last: usize,
) -> usize {
   // SAFETY: the original's own arguments.
   unsafe { row_text(POLLS, size, color, rgba, text, length, last) }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_highest_role_with_a_color_wins() {
      let roles = HashMap::from([
         (1, (0, 0)),
         (2, (5, 0x11_22_33)),
         (3, (9, 0)),
         (4, (7, 0x44_55_66)),
         (5, (7, 0x77_88_99)),
      ]);
      assert_eq!(highest(&roles, &[1, 2, 3]), 0x11_22_33);
      assert_eq!(highest(&roles, &[2, 4]), 0x44_55_66);
      assert_eq!(highest(&roles, &[5, 4]), 0x44_55_66);
      assert_eq!(highest(&roles, &[1, 3, 99]), 0);
      assert_eq!(highest(&roles, &[]), 0);
   }

   #[test]
   fn colors_are_solid() {
      assert_eq!(solid(0x11_22_33), Some(0x1122_33FF));
      assert_eq!(solid(0), None);
   }
}
