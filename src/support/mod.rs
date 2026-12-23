//! Paths, output and the command line, for jayos-todoist.
//!
//! WHY A COPY AND NOT A DEPENDENCY
//!
//! These three files are JayOS's `rust/crates/jayos-core/src/{cli,emit,
//! paths}.rs` at JayOS commit 7888e45a, copied whole with their tests, when
//! the Todoist command moved out of that tree into this repository. A git
//! dependency on JayOS's workspace would make this repository's build depend
//! on the one it moved out of -- the coupling the move exists to remove --
//! and jayos-video, jayos-moonlander, jayos-bluetooth, jayos-sony-xm5 and
//! jayos-audio made the same choice for the same reason. A crate of JayOS's
//! published for the others to share would be the same coupling, made
//! permanent: a release here would wait on a release there.
//!
//! `paths` matters most: the token file and `settings.json`, whose
//! `todoistToken` key the command reads, have to be where JayOS's Paths.qml
//! and paths.sh put them, so the copy keeps JayOS's resolution order exactly
//! rather than a simplified one that would agree on most machines. A
//! settings file the shell wrote under `QS_SHELL_DIR`, or under the root a
//! running shell published, is the one read here too.
//!
//! The edits are two module paths -- `crate::emit` in `cli`, and a doc link
//! in `emit` -- since the modules sit under `support` here, and two
//! functions added to `emit`: `success_with_id`, the envelope `subtask` and
//! `comment` print with the id of what they made, and `success_queued`, the
//! envelope of a change kept on this machine to be sent. The two paths are
//! the ones jayos-video's copies carry, and the three files are that
//! repository's `src/support/{cli,emit,paths}.rs` byte for byte but for those
//! functions. They are in `emit` and not beside the verbs, because
//! tools/contract.sh reads the envelope's keys from `emit`'s functions into
//! contract/reply-keys.txt.
//!
//! A fix to one copy is a fix to one copy: a change to any of these files in
//! JayOS is carried here by hand, diffed from the commit above.

pub mod cli;
pub mod emit;
pub mod paths;
