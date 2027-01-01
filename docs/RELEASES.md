# Releases

A jayos-todoist release is a signed tag, `vMAJOR.MINOR.PATCH`, on `main`,
whose `VERSION` file says `MAJOR.MINOR.PATCH` -- and `Cargo.toml`'s version
and the checkout recipe's `pkgver` say the same, which
`tests/shell/test-packaging.sh` holds. JayOS builds a release and nothing
else: its recipe, `pkgbuilds/jayos-todoist/PKGBUILD` there, pins one by tag
and by commit, and its suites hold its top bar, its Todoist popup, its
launcher, its Todoist page and its doctor to the same release's `contract/`,
which it vendors. A recipe that built whatever `main` held at the moment of
the build would let two machines a day apart hold two packages under one
version, and JayOS's copy of the contract name a commit `main` had moved
past. The scripts here are jayos-video's with the name changed, so one key
and one habit sign every jayos-* release.

## Making one

On `main`, up to date with origin, with `VERSION`, `Cargo.toml` and
`packaging/arch/PKGBUILD` raised to the version to release and that commit
pushed:

    tools/release.sh            # a dry run: the version, and every refusal
    tools/release.sh --apply    # the signed tag, checked and pushed

It refuses a branch other than `main`, a `main` that is not `origin/main`,
changes to tracked files, a `VERSION` that is not `MAJOR.MINOR.PATCH` or not
newer than the newest release, a commit already released, a commit whose
`tools/check.sh` does not pass -- run in a worktree of the commit itself,
since this repository has no CI and that check is the gate a release stands
on -- signing that is not SSH, no signing key, and a
`.github/allowed_signers` on `origin/main` with no key in it. The releases it
counts are origin's tags, not the clone's: a tag made in a clone and never
pushed is no release. After the tag is made it is verified against
`origin/main`'s `.github/allowed_signers`, as the workflow will verify it, and
a tag that fails is deleted before anything is pushed.

`.github/workflows/release.yml` runs on the pushed tag. It holds no key and
makes no tag, and it runs in two jobs. `check`, whose token can read and
nothing more, has `tools/publish-release.sh verify` ask again that the tag
is annotated, signed by a key `origin/main`'s `.github/allowed_signers`
lists -- `main`'s, never the tag's own tree's, so a tag cannot bring the key
that signs it -- on `main`, and that `VERSION` at the tag is its version,
and runs `tools/check.sh` at the tag. `publish` runs once `check` has
passed, and is the one job whose token may write: it verifies the tag
again, `notes` writes the release's notes, the commits since the release
before it, counting only tags that verify as releases, and `publish` makes
the GitHub release with them. It builds nothing, so no build script of a
crate, nor any test, runs where a token could write a release: a step can
read its job's token out of the runner whether or not it is handed it.

Ubuntu's runner has no mold, the linker the recipe builds with, so the
workflow installs it from Ubuntu's archive before the check. Without it the
check links with Rust's own linker and lists that link as not exercised.

The check holds every shell script to ShellCheck with
`--extended-analysis=false`, an option ShellCheck took from 0.10.0, and
Ubuntu 24.04's archive carries 0.9.0, which refuses it. So the workflow
installs ShellCheck 0.12.0 from the project's own release before the check,
refused unless the tarball has the sha256 that jayos-localsend's and
jayos-bitwarden's workflows pin for it. The machine that makes a release
needs ShellCheck 0.10 or later as well, since 2026-12-06: without it the
check ends with its ShellCheck step not exercised, exit 2, and
`tools/release.sh` refuses the commit.

Then, in JayOS, `tools/package-release.sh jayos-todoist <version> --apply`
pins the release: it fetches the tag, verifies it against JayOS's own
`.github/allowed_signers`, writes its version and commit into the recipe, and
vendors its `contract/` into `tools/fixtures/jayos-todoist-contract/` there,
with their sums. That is a change to JayOS, made and committed there, and its
suites say whether the release still fits.

## The key

`.github/allowed_signers` holds the public half of the release key that
JayOS's, jayos-audio's, jayos-bluetooth's, jayos-moonlander's and
jayos-video's files hold, one line in ssh-keygen's ALLOWED SIGNERS format
with `namespaces="git"`. The clone that signs needs
`git config gpg.format ssh` and
`git config user.signingkey <the public key's file>`.

For each release: raise `VERSION` (and `Cargo.toml` and the checkout recipe's
`pkgver` with it), merge to `main`, then `tools/release.sh`, then
`tools/release.sh --apply`, then JayOS's
`tools/package-release.sh jayos-todoist <version> --apply`.

The first was 1.0.0, made on 2026-12-04: the command as it left JayOS, with
what was added to it here before any release. 1.0.1, made on 2026-12-08,
fixed two panics, over a `Retry-After` of any size and a time fixed past the
clock's last day, said when the token file is open to other accounts, and
moved to ureq 3.6.0 over aws-lc-rs; JayOS's recipe pins it. A recipe that
pins none is refused before makepkg clones anything, and JayOS's Todoist page
then says so where it would offer the install.

1.1.0 is a minor release. It adds six verbs, `matrix`, `calendar`,
`priority`, `review`, `subtask` and `delete` (`docs/TODOIST.md`), a word
for `postpone`, `none`, which takes a task's date away, two keys to every
task, `parent_id` and `added`, and one to the envelope, `id`, which
`subtask` prints. Every verb, key and envelope of 1.0.x is as it was, with
keys after the ones it had, and one sentence changed: `postpone`'s refusal
of a word it does not take names `none` among the words it does. Of the
contract's `.txt` files, `verbs.txt` names the six after `due-soon`,
`task-keys.txt` the two keys after `project_id`, and `reply-keys.txt` `id`
after `message`, its header saying when `id` is given. `contract/VERSION`
stays 1, since no file's schema has moved: each lists what it listed, and
more. Minor and not major for that reason: a JayOS that pins 1.0.1 runs
nothing that 1.1.0 answers differently but in that one refusal's words, and
a reader of the keys it knows finds them where they were. The change in
JayOS that uses the first three reads `verbs.txt` of the package installed,
and offers its matrix only where `matrix` and `priority` are named and the
calendar's tasks only where `calendar` is, so that change and this release
can land in either order. A `verbs.txt` that names `review` is of a release
whose `postpone` takes `none` and whose tasks carry the two keys.

1.2.0 is a minor release. It adds nine verbs, `edit`, `comments`,
`comment`, `labels`, `sections`, `filter`, `schedule`, `unschedule` and
`sync` (`docs/TODOIST.md`); seven keys to every task, after `added`:
`description`, `labels`, `section_id`, `recurrence`, `duration`,
`deadline` and `comment_count`; three to every task view, `offline`,
`synced_at` and `queued`, and two to `projects`, `offline` and `synced_at`;
and one to the envelope, `queued`. A copy of the account, kept by `sync`,
serves every view where Todoist cannot be reached, and a change made then is
queued and sent once it can be. `complete`, `reopen`, `priority` and
`delete` are Sync commands now, each with a UUID, where they were REST
requests, so that each is queued offline and made once when sent again;
their envelopes, words and exits are as they were, but that a request that
may have run -- no answer, a 5xx, a 429 asked twice -- answers `{"ok": true,
"queued": true, ...}` with exit 0, where it failed with exit 1, since it
will be made, and that a command Todoist refuses says its tag. Of the
contract's `.txt` files, `verbs.txt` names the nine after `delete`,
`task-keys.txt` the seven after `added`, `status-keys.txt` and
`projects-keys.txt` theirs after `cached_at`, `reply-keys.txt` `queued`
after `id`, and eight files are new: `labels-keys.txt`, `label-keys.txt`,
`sections-keys.txt`, `section-keys.txt`, `comments-keys.txt`,
`comment-keys.txt`, `sync-keys.txt` and `dropped-keys.txt`, which
`files.txt` names. `contract/VERSION` stays 1, since no file's schema has
moved. Minor and not major: a reader of the keys 1.1.0 printed finds them
where they were, and a JayOS that pins 1.1.0 runs nothing that 1.2.0
answers differently but a change sent while Todoist failed, which it is now
told will be made. A `verbs.txt` that names `sync` is of a release with all
of it, so JayOS can offer each feature where the installed package's
`verbs.txt` names its verbs, and pin either release.

1.2.1 is a patch release, and the contract is as 1.2.0 left it. A task closed
or deleted while Todoist cannot be reached takes every task under it out of
the views, where a close left them all and a delete the ones below the first
level, and a sync takes away kept comments and filter answers past 30 days.
And a search Todoist refused, or that could not reach it, prints why, in the
object a filter prints, where it printed an empty list that read as nothing
found. JayOS's launcher already says it, and its popup, which took a list
alone, says Todoist could not be read until a later JayOS gives the reason.

## What has run, and what has only been read

Run, in a container that is not Arch: `tests/shell/test-packaging.sh`, with
`steps.sh package` into a scratch directory, `steps.sh check` against a
stand-in cargo, and the checkout recipe's functions against a stand-in
`steps.sh`; and `tests/shell/test-cli.sh` over the debug build.
`tests/shell/test-release.sh` makes scratch repositories with git, and
holds the workflow's ShellCheck step, by its text, to come before the check
and to pin its tarball; it is listed in `docs/TODOIST.md` with what was run
where.

Run on GitHub's runners: the release workflow, once, for v1.0.0, which
verified the tag, passed the check and published the release with `gh
release create` -- as the one job it was then. Read, not run: makepkg over
either recipe; pacman installing what it makes; and the workflow as the two
jobs it is now, its ShellCheck step among them, which no tag has run yet.
