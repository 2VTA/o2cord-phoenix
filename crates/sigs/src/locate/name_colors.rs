//! o2cord: where Discord picks the color of a person's name, for the places
//! that show it without the color of their role.
//!
//! * the people in a voice channel, in the channel list,
//! * the role over a group of the member list,
//! * a mention in a message,
//! * who reacted to a message, and who voted in a poll.
//!
//! Each is found on its own, so one Discord changed leaves the others.

use std::collections::BTreeSet;

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Op,
   },
};

/// The people of a voice channel.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Voice {
   /// `name(out, div, env) -> out`, which gives the box around a name its
   /// color.
   pub name:  usize,
   /// `color(out, div, rgba) -> out`, which it calls.
   pub color: usize,
   /// `leaf(out, id, div, &props, &key) -> out`, the name itself, drawn again
   /// only when its key changes.
   pub leaf:  usize,
}

/// The role over a group of the member list.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Header {
   /// `header(group, its length, ..)`.
   pub func:  usize,
   /// Where it calls `color(element, rgba) -> element`.
   pub color: usize,
   /// How many arguments `func` takes.
   pub args:  usize,
}

/// A list of people with a name on each row.
#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct List {
   /// Where a row calls `user(users, &id)`.
   pub user: usize,
   /// Where it calls `text(size, color, rgba, text, its length, _)` after.
   pub name: usize,
}

fn x86(ix: &Index<'_>) -> Found<()> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   Ok(())
}

/// Whether the code at `at` starts with `opening`, the layouts a detour reads
/// in it included.
fn opens_with(ix: &Index<'_>, at: usize, opening: &[u8]) -> bool {
   ix.image.read(at, opening.len()) == Some(opening)
}

/// `name` of [`Voice`]: `if *env[0] { color(out, div, *env[1]) }`.
const VOICE_NAME: &[u8] = &[
   0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0xB8, 0, 0, 0, 0x4C, 0x89, 0xC7, 0x48, 0x89,
   0xCE, 0x49, 0x8B, 0x00, 0x80, 0x38, 0x00, 0x74, 0x11, 0x48, 0x8B, 0x47, 0x08, 0x44, 0x8B, 0x00,
];

pub fn voice(ix: &Index<'_>) -> Found<Voice> {
   x86(ix)?;
   let mut names = Vec::new();
   let rows = ix.source("sidebar_voice/rows.rs");
   for row in rows.iter() {
      for callee in row.calls() {
         if opens_with(ix, callee, VOICE_NAME) {
            names.push((callee, row.start));
         }
      }
   }
   names.sort_unstable();
   names.dedup();
   let (name, row) = crate::only(names, "voice names")?;
   let color = ix.func(name)?.call(0)?.start;
   // The name's element is boxed with its properties (0x88 bytes) and its key
   // (0x58 bytes), and nothing else makes one.
   let leaves = ix
      .func(row)?
      .calls()
      .into_iter()
      .collect::<BTreeSet<_>>()
      .into_iter()
      .filter(|&callee| {
         ix.function(callee).is_some_and(|func| {
            func.start == callee
               && (0xE0..=0x160).contains(&func.size())
               && ix.call_sites(callee).len() == 1
               && has_bytes(ix, &func, &[0xB9, 0x88, 0, 0, 0])
               && has_bytes(ix, &func, &[0x6A, 0x58, 0x59])
         })
      })
      .collect();
   Ok(Voice {
      name,
      color,
      leaf: crate::only(leaves, "voice name elements")?,
   })
}

fn has_bytes(ix: &Index<'_>, func: &Func<'_>, bytes: &[u8]) -> bool {
   ix.image
      .read(func.start, func.size())
      .is_some_and(|code| code.windows(bytes.len()).any(|window| window == bytes))
}

pub fn header(ix: &Index<'_>) -> Found<Header> {
   x86(ix)?;
   let converts = ix.func(voice(ix)?.color)?.calls();
   let mut headers = Vec::new();
   for at in ix.text(b"CHANNEL_MEMBERS_A11Y_LABEL") {
      for func in ix.loaders(at..at + 1).iter() {
         // `color(element, rgba)` turns the color into the kind an element
         // keeps, as the voice one does, and hands it on.
         let colors = func
            .calls_at()
            .into_iter()
            .filter(|&(_, callee)| {
               ix.function(callee).is_some_and(|callee| {
                  let calls = callee.calls();
                  callee.size() <= 0x50 && calls.len() == 2 && converts.contains(&calls[0])
               })
            })
            .collect::<Vec<_>>();
         if let &[(site, _), ..] = colors.as_slice() {
            headers.push((func.start, site, colors.len()));
         }
      }
   }
   let (func, color, colors) = crate::only(headers, "member list headers")?;
   if colors != 1 {
      return Err(format!("{colors} colors in the member list's header"));
   }
   let args = crate::locate::stack_arity(ix, &ix.func(func)?).unwrap_or(4);
   Ok(Header { func, color, args })
}

/// `style(out, &text, at) -> out`, which copies the 0x60 bytes of style of the
/// 0x68 byte run `at` is in, out of the runs at 0x20.
const STYLE: &[u8] = &[
   0x56, 0x57, 0x48, 0x89, 0xC8, 0x48, 0x8B, 0x4A, 0x20, 0x4C, 0x6B, 0x4A, 0x28, 0x68,
];

/// The style of the text at a place in a message, its mention included.
pub fn mention_style(ix: &Index<'_>) -> Found<usize> {
   x86(ix)?;
   let mut styles = ix
      .source("discord-desktop-markup/src/lib.rs")
      .iter()
      .flat_map(Func::calls)
      .collect::<BTreeSet<_>>();
   for at in ix.text(b"mention-pill") {
      for func in ix.loaders(at..at + 1).iter() {
         styles.extend(func.calls());
      }
   }
   let styles = styles
      .into_iter()
      .filter(|&callee| opens_with(ix, callee, STYLE))
      .collect();
   crate::only(styles, "text styles")
}

/// Who reacted, and who voted in a poll.
pub fn lists(ix: &Index<'_>) -> Found<(List, List)> {
   x86(ix)?;
   let mut reactors = Vec::new();
   for at in ix.text(b"reactor-name") {
      for func in ix.loaders(at..at + 1).iter() {
         let Some(loaded) = func.steps().iter().find_map(|step| {
            matches!(step.op, Op::Addr { target, .. } if target == at).then_some(step.at)
         }) else {
            continue;
         };
         let calls = func.calls_at();
         let before = calls.partition_point(|&(site, _)| site < loaded);
         // `text(..)`, then one call that cuts it to a line, then its name.
         if before >= 4 {
            reactors.push((calls[1], calls[before - 2]));
         }
      }
   }
   let ((user_site, user), (name_site, name)) = crate::only(reactors, "rows of reactors")?;
   let mut voters = Vec::new();
   for site in ix.call_sites(name) {
      let Some(func) = ix.function(site) else {
         continue;
      };
      if func.start <= name_site && name_site < func.end {
         continue;
      }
      let users = func
         .calls_at()
         .into_iter()
         .filter(|&(at, callee)| callee == user && at < site)
         .collect::<Vec<_>>();
      if let &[(user, _)] = users.as_slice() {
         voters.push(List { user, name: site });
      }
   }
   Ok((
      List {
         user: user_site,
         name: name_site,
      },
      crate::only(voters, "rows of voters")?,
   ))
}
