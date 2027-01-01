# How jayos-todoist works

`jayos-todoist` is the one command between the JayOS shell and a Todoist
account. The shell never speaks to Todoist itself: its top bar, its Todoist
popup, its launcher and its Todoist page run this command from `/usr/bin`
(`Paths.pkgBin` in its QML, `QS_PKG_BIN` in its shell scripts) and read what
it prints. Each claim below says what it stands on: **run** where a test here
runs it, **read** where it stands on Todoist's API reference or on another
program's code, read and not run.

## The verbs

| Verb | Asks Todoist | Prints |
|---|---|---|
| `status` | `GET /api/v1/tasks/filter?query=today \| overdue&lang=en&limit=200` | `{configured, count, overdue, tasks, error, stale, cached_at}` |
| `complete <id>` | `POST /api/v1/sync` with one `item_close` | `{"ok": true}`, or `{"ok": true, "queued": true, ...}` where Todoist cannot be reached, or `{"ok": false, "error": ...}` and exit 1 |
| `add [--project=<id>] <text...>` | `POST /api/v1/tasks/quick` with `{"text": ...}`, then `POST /api/v1/tasks/<new id>/move` with `{"project_id": ...}` where the text names no project | the same envelope, and `message` where the move did not happen |
| `search <term...>` | `GET /api/v1/tasks/filter?query=search: <term>&lang=en` | a list of tasks, or what `status` prints with why in `error` where Todoist could not be asked |
| `check` | what `status` asks | lines for a person, and exit 0 only when the token works |
| `upcoming [days]` | `GET /api/v1/tasks/filter?query=today \| next <days> days&lang=en&limit=200` | what `status` prints |
| `project <id>` | `GET /api/v1/tasks?project_id=<id>&limit=200` | what `status` prints |
| `projects` | `GET /api/v1/projects?limit=200` | `{configured, projects, error, stale, cached_at}` |
| `reopen <id>` | `POST /api/v1/sync` with one `item_uncomplete` | the envelope `complete` prints |
| `postpone <id> <when>` | `GET /api/v1/tasks/<id>`, then `POST /api/v1/tasks/<id>` with the new date, or with `{"due_string": "no date", "due_lang": "en"}` for `none` | the same envelope, and `message` where `none` found no date to take |
| `due-soon [minutes]` | `GET /api/v1/tasks/filter?query=today \| tomorrow&lang=en&limit=200` | what `status` prints, of the tasks due at a time in the next minutes not named before |
| `matrix [days]` | `GET /api/v1/tasks/filter?query=overdue \| today \| next <days> days \| p1 \| p2 \| p3&lang=en&limit=200` | what `status` prints, every task of the page, by priority |
| `calendar [days]` | `GET /api/v1/tasks/filter?query=overdue \| today \| next <days> days&lang=en&limit=200` | what `status` prints, every task of the page, by day and time |
| `priority <id> <level>` | `POST /api/v1/sync` with one `item_update` of `{"priority": 5 - level}` | the envelope `complete` prints |
| `review` | `GET /api/v1/tasks?limit=200`, then the same with `&cursor=<next_cursor>`, five pages at most | what `status` prints, up to 1000 tasks, by priority |
| `subtask <parent-id> [--due <when>] <text...>` | `POST /api/v1/tasks` with `{"content": ..., "parent_id": ...}`, and `"due_date"` where `--due` is given | `{"ok": true, "id": <the new task's>}`, or `message` in place of `id` where Todoist names none, or the failure `complete` prints |
| `delete <id>` | `POST /api/v1/sync` with one `item_delete` | the envelope `complete` prints |
| `edit <id> [fields]` | `POST /api/v1/sync` with an `item_update` of the fields, then an `item_move` for `--project` or `--section`; `GET /api/v1/tasks/<id>` first for `--section none` alone | the envelope `complete` prints |
| `comments <id>` | `GET /api/v1/comments?task_id=<id>&limit=200` | `{configured, comments, error, stale, cached_at, offline, synced_at}` |
| `comment <id>`, its text on stdin | `POST /api/v1/sync` with one `note_add` | the envelope, with `id`, the comment's, where Todoist says it |
| `labels` | `GET /api/v1/labels?limit=200` | `{configured, labels, error, stale, cached_at, offline, synced_at}` |
| `sections [project-id]` | `GET /api/v1/sections?limit=200`, with `&project_id=<id>` where one is given | `{configured, sections, error, stale, cached_at, offline, synced_at}` |
| `filter <query...>` | `GET /api/v1/tasks/filter?query=<query>&lang=en&limit=200` | what `status` prints, every task of the page, by day |
| `schedule <id> <YYYY-MM-DDTHH:MM> <minutes>` | `GET /api/v1/tasks/<id>`, then `POST /api/v1/sync` with one `item_update` of `due` and `duration` | the envelope `complete` prints |
| `unschedule <id>` | `GET /api/v1/tasks/<id>`, then `POST /api/v1/sync` with one `item_update` of `due` and `duration` | the same envelope, and `message` where it has no time to take |
| `sync` | `POST /api/v1/sync` with the queued `commands`, where there are any, then with `sync_token` and `resource_types` | `{ok, error, full, synced_at, tasks, sent, queued, dropped}`, exit 1 where `ok` is false |

`contract/verbs.txt` lists them, made from the dispatch in `main()`.
`contract/status-keys.txt`, `task-keys.txt`, `projects-keys.txt`,
`project-keys.txt`, `labels-keys.txt`, `label-keys.txt`, `sections-keys.txt`,
`section-keys.txt`, `comments-keys.txt`, `comment-keys.txt`, `sync-keys.txt`
and `dropped-keys.txt` list the keys, made from the structs that print them,
and `reply-keys.txt` the envelope's, made from the functions of
`src/support/emit.rs` that print it. A verb a desktop may use is one
`verbs.txt` names: it is the list of what an installed package does, and
JayOS reads the installed one, `/usr/share/jayos-todoist/contract/verbs.txt`,
rather than a version. The envelope's keys print in
serde_json's order, which is the alphabet's: `{"id":"n9","ok":true}`. A
reader reads them by name.

A task is `{id, content, priority, due, url, day, time, recurring,
project_id, parent_id, added, description, labels, section_id, recurrence,
duration, deadline, comment_count}`, the first five as the shell has always
read them. `due` is
Todoist's `due.date`, a day or a day and a time, and empty for a task with
none. `day` and `time` are when it falls on this machine's clock, `YYYY-MM-DD`
and `HH:MM`, and `time` is empty for a task due on a day. Todoist sends a time
two ways: floating, `2026-12-04T09:30:00`, which is that time wherever the
person is and is read as written; and fixed, `2026-12-03T22:30:00Z`, an
instant in UTC, which is moved to the local offset, so that a task fixed to
another zone lands on the day the clock here says, and is overdue by that
day rather than by the date in UTC. A fixed time the offset would carry
past the end of 9999, the last day the program's clock library holds, is
read as written, where moving it panicked and ended the run with nothing
printed. `recurring` is `due.is_recurring`. `parent_id` is the task this one
is a subtask of, and empty for one at the top. `added` is the day the task
was made, from Todoist's `added_at`, an instant in UTC moved to this
machine's clock as a fixed time is, and empty where Todoist gives none.
**Run**: the unit tests of each shape on clocks ten hours either side of
UTC, one at the end of 9999 among them, and of a parent and a day made on
both clocks, and `tests/shell/test-api.sh` on a clock ten hours ahead, those
too. **Read**: the three shapes, from the reference's *Due dates*, and
`parent_id` and `added_at`, null where unknown, from its *Tasks*.

The seven after `added` came in 1.2.0. `description` is the task's, as
written, and empty for none. `labels` is the list of its labels' names, in
Todoist's order, and empty for none. `section_id` is the section it is in,
and empty for none. `recurrence` is the rule of a repeating date, Todoist's
`due.string`, `every monday 9am`, and empty for a date that does not repeat:
what an editor shows in place of a date that is not one day. `duration` is
how long it takes, in minutes, and 0 for none; a duration Todoist keeps in
days is that many days of minutes, and an amount or a unit that is not one
is 0. `deadline` is the day it must be done by, `YYYY-MM-DD`, and empty for
none: a deadline is a day and never a time, and whatever follows its first
ten characters is not read. `comment_count` is how many comments it has,
counted from the copy `sync` keeps, with the comments still queued, and 0
where no copy holds the task's: Todoist's own `note_count` is deprecated,
and the reference says it "only returns 0". A desktop that wants a task's
comments asks `comments`. **Run**: the unit tests of each key over every
shape, and `tests/shell/test-offline.sh` over a copy that holds each.
**Read**: the fields, from the reference's *Tasks* and its Sync *Tasks*, and
`note_count`'s deprecation from its *Get Task*.

**`upcoming` is today and the days after it.** `upcoming 7`, the default, is
today and the six days after; any number from 1 to 28 is taken, a larger one
is 28, and one that is not a number is 7. Overdue tasks are left to `status`,
whose view lists them, and undated ones fall on no day. The filter asks
Todoist for `today | next N days`; whether `next N days` counts today is not
something the reference says, so today is joined to it, and the program then
keeps exactly the window by each task's `day`, whatever the filter's edges.
**Run**: the unit tests of the window and the stand-in's cases over a week
with a task on each edge. **Read**: that Todoist reads `next N days`, from
its help on filters, which the reference links to and does not reproduce.

**The clock is read once, before any request.** `day`, `time`, today and
the overdue count all come from the local offset, which time 0.3.55 refuses
to read while the process has a second thread (`src/sys/refresh_tz/unix.rs`,
since that thread could be changing `TZ`). ureq 3.6.0 looks a host name up
on a thread of its own whenever a request has a deadline
(`src/unversioned/resolver.rs`, `resolve_async`), every request here has
one, and a lookup that outlived its deadline leaves the thread running. So
`main` reads the clock before it parses its arguments, and everything after
is handed that reading; read after a request, the offset fell back to UTC
whenever the thread was still alive, and a morning in Sydney counted
yesterday's tasks as due today. **Run**: a unit test that reads `main()` for
the order and the code for a second read, and the stand-in's case through
`localhost`, a name that is looked up on that thread. **Read**: the thread,
and time's refusal while it lives, from the two crates' sources; no test
here makes the thread outlive a request, so the race itself has not run.

**`project` is every task still open in one project**, dated or not, sorted
and counted as `status` is and cut to fifty. `projects` lists the account's
projects, each `{id, name, color, inbox}`: `color` is Todoist's name for it,
and `inbox` marks the Inbox, where Quick Add puts a task that names no
project. A project's id is held to what a task's is (below) before anything
is sent, and one that is not an id is `"not a project id"`. **Run**: the
stand-in's cases. **Read**: the fields, from the reference's *Projects*.

**`status` exits 0 even when it failed.** The shell polls it and reads
`error` out of the document: `"unauthorised"` for a 401 or 403, `"http
<code>"` for another status, and `"unreachable"` for a network that did not
answer or a body that would not parse. A non-zero exit would tell a poller
nothing it does not already have. **Run**: `tests/shell/test-cli.sh` with no
token, `tests/shell/test-api.sh` over a 401, a 403, a 404, a 500, a body
that is not JSON, one cut short and a connection closed unanswered, and the
unit tests of the error's words.

**The count is everything due, and the list is twenty.** `count` and
`overdue` count every task the filter matched, up to the 200 a page holds,
where Todoist's default page of fifty would have stopped the count at fifty;
`tasks` holds the first twenty by day, then priority, then content
(`upcoming` and `project` hold fifty, `matrix` and `calendar` the whole
page, and `review` up to 1000, in orders of their own, below). A task is overdue when the day it falls
on is before today in the local time zone, so an evening's task is not red
for anyone west of Greenwich. **Run**: the unit tests, and the stand-in's
cases of the page asked for.

**`add` lands in today.** Text with no word that reads as a date --
`today`, `tomorrow`, a weekday, a month, `next `, `in `, `at `, `am`, `pm`
or `/`, matched as substrings -- gets ` today` appended, so a quick add lands
in the view the shell shows. Todoist's own Quick Add parser does the rest:
`p1`, `#Project`, `@label` and natural-language dates are parsed by the
server, as typing them into Todoist would. **Run**: the unit tests of the
hint. **Read**: what Quick Add parses, from the API reference's *Quick Add*.

**A close can be undone, and a task moved to another day.** `complete` is
one `item_close`, a Sync command, which does what Todoist's own apps do: a
task is completed, and a repeating one moved to its next date. `reopen` is
one `item_uncomplete`, which opens a closed task again, and is what the
popup's Undo runs in the seconds after a close. Both are Sync commands, and
not `POST /tasks/<id>/close` and `/reopen` as they were before 1.2.0, so
that each carries a UUID and is queued where Todoist cannot be reached
(*Offline*, below): a close sent again by its UUID is not a repeating task
moved on by two dates. A close Todoist refuses, or a request it refuses
whole, says `could not close the task`, and no more, as it always has. A repeating task is not closed by a close but moved to its next
date, which a reopen does not move back, so the popup offers no Undo for one
and reads `recurring` to know. `postpone` takes `tomorrow`; `next week`, the
Monday after today, as Todoist's own scheduler means it; or a date,
`YYYY-MM-DD`, today or later. It reads the task first: one due on a day, or
with no date, is given the new day as `due_date`, and one due at a floating
time is given the new day at the same time, as `due_string`
`YYYY-MM-DD HH:MM` with `due_lang` `en`, which is how Todoist writes a
floating time in its own `due.string`. A repeating task is refused, since
the reference says a date set from a date "does not allow you to create
recurring due dates", so the new day would end the repetition; so is a time
fixed to a zone, an instant this program would have to move in a zone it
does not know. Both are left to Todoist. **Run**: the unit tests of each
word and each shape, and the stand-in's cases of every one, which hold what
is read, what is written and that a refusal writes nothing. **Read**: that
Todoist parses the `due_string` as a floating time, from the reference's
*Due dates*.

**`postpone <id> none` takes a task's date away.** The one word `none`, in
any case, and no other: `no date` and `clear` are refused with the rest, so
that a slip of the keyboard is not read as a date taken away. The task is
read first, as for a day. One with a date that does not repeat is sent
`{"due_string": "no date", "due_lang": "en"}`, a time fixed to a zone among
them, since taking that away moves nothing in its zone. A repeating task is
refused, as for a day, since its date is its rule and taking it away would
end the repetition. One that has no date already is sent nothing, and the
answer is `{"ok": true, "message": "it has no date"}`. A word `postpone`
does not take is refused before anything is sent, saying `postpone takes
tomorrow, next week, none, or a date from today on, YYYY-MM-DD`. **Run**: the
unit tests of the word and of each shape, and the stand-in's cases of a day,
a floating time, a fixed one, a repeating task and one with no date, of
`NONE`, of four words refused with nothing sent, and of a read and an update
refused. **Read**: that `no date` removes a date where Todoist reads a date
from words, from its help, *Introduction to dates and time*, which says to
type `no date` in a task's date field. The API reference, read as its
`openapi.json` on 2026-12-15, does not say how an update removes a date, so
that the update reads `due_string` with the same parser stands on the help
and not on the reference.

**An id is letters, digits, `_` and `-`.** A task's id goes into a
request's path, or a command's arguments and a file's name, so every verb
that takes one refuses one with a `/`, a `?` or anything else before
anything is sent: `../projects` would otherwise ask Todoist for another
path, with the token. Since 1.2.0 the ids of `complete`, `reopen`,
`priority`, `delete`, `edit`, `comment`, `schedule` and `unschedule` go in a
command, and are held to the same, since a queued command is kept and sent
later.
`subtask` holds its parent's id to the same, and the id it prints to the
same before it prints one, since that id is what `delete` is given to undo
a split. **Run**: the unit test, and the stand-in's cases, which hold that
nothing is sent.

**A default project.** `add --project=<id>` is the shell's default project
for quick add. Quick Add takes no project but the one the text names, so a
task whose text names none, no word that starts with `#`, is added and then
moved there, unless it landed there already. A move that fails leaves the
task added, in the Inbox, and says so in `message` with `ok` still `true`: a
caller that read a failure as no task, and added again, would make two.
Without `--project`, the answer to the add is not read, as before. **Run**:
the stand-in's cases of each. **Read**: that Quick Add takes no project
field, and that its answer is the new task, from the reference's *Quick
Add* and *Move Task*.

**`due-soon` names each task once, a lead ahead of its time.** It is the
shell's reminders: run once a minute while they are on, with the lead the
person chose, ten minutes where none is given and a day at most, it prints
the tasks due at a time from now to the lead's end, the earliest first, and
the shell raises a notification for each. A task due on a day and not at a
time is never named, having no moment to be ahead of. `reminded.json`, in the
cache directory below and 0600 as everything there is, records each task
named with its `due`, so the next minute's run leaves it out, and a task
moved to another time is named again, for that one; a record more than a
day past its time is dropped as the next is made. Where the record cannot
be kept, nothing is named and `error` is `"no record"`, since naming the
tasks without it would name them every minute until they were due. A
failure names nothing and serves nothing kept, since a reminder from an old
answer could be of a task already done. **Run**: the unit tests of the
window and the moment, and `tests/shell/test-api.sh` over the window's ends,
a day's task, a time fixed to a zone and one floating on a clock ten hours
ahead, a second run, a moved task, the record's pruning and its mode, a lead
past a day, a failure, and a record that cannot be kept.

**`matrix` is the tasks an Eisenhower matrix sorts.** Every open task that
is overdue, due today or due in the window, and every one marked p1, p2 or
p3 whatever its date, or with none. `matrix 7`, the default, is the overdue,
today and the six days after, the window `upcoming 7` has; any number from
1 to 28 is taken, a larger one is 28, one below 1 is 1, and one that is not
a number is 7. The filter asks Todoist for `overdue | today | next N days |
p1 | p2 | p3`, `today` alone where the window is a day, and the program then
keeps exactly the matrix by each task's `day` and `priority`, as `upcoming`
keeps its window: a p4 task with no date, or due past the window, is the
backlog, and is left out. It prints what `status` prints, with every task of
the page of 200, so `count` is the number listed and `overdue` the overdue
among them, sorted by priority, the highest first, then by day, the dated
before the undated, then by content. Which quadrant a task goes in is the
shell's to say: this lists, and `priority` sets. Kept as
`matrix-<days>.json`. **Run**: the unit tests of the filter, the window, the
backlog, the order and the page, and `tests/shell/test-api.sh` over a task
on each edge of the window, a p4 and a p1 to p3 with no date and with a date
past it, windows from -3 to 90 and one that is not a number, a page of 200,
and the last answer served and not served. **Read**: that Todoist's filters
take `overdue`, `today`, `next N days`, `p1` to `p3` and `|` for "or", and
that `p4` is no priority, from its help, *Introduction to filters*, which
the reference does not reproduce; and that a page holds 200 at most, from
the reference's *Get Tasks By Filter*.

**`calendar` is the days a calendar marks.** The overdue, today's and those
of the days after it to the window's end, each with its `day` and `time` on
this machine's clock. `calendar 42`, the default, is today and the
forty-one days after, six weeks; any number from 1 to 92 is taken, a larger
one is 92, one below 1 is 1, and one that is not a number is 42. Unlike
`upcoming`, the overdue are listed, since a calendar marks the days gone
that still hold a task; an undated task falls on no day, and is not. The
filter asks for `overdue | today | next N days`, `overdue | today` where the
window is a day, and the program keeps exactly the window by each task's
`day`. Every task of the page is listed, by day; within a day, those due on
the day first, then those due at a time, by time; of one time the most
urgent first; and then by content. Kept as `calendar-<days>.json`. **Run**:
the unit tests of the filter, the window, the order and the page, and the
stand-in's cases over the window's edges, a task past it marked p1, a time
fixed to a zone on a clock ten hours ahead, windows from 0 to 200 and one
that is not a number, a page of 200, and the last answer served and not
served. **Read**: the filter's words, from the same help.

**`priority` sets a task's priority, p1 the highest.** It takes the level as
Todoist's apps name it, `1` to `4` or `p1` to `p4` in either case, and sends
the API's number for it, `{"priority": 5 - level}` and nothing else, in one
`item_update` sent to `POST /api/v1/sync`, which was a `POST
/api/v1/tasks/<id>` before 1.2.0: `p1` is sent as 4. Every task this program prints
keeps the API's number in its `priority` key, as it always has. The task is
not read first, as `postpone` reads it: an update that names its priority
alone leaves its date as it was, so a repeating task is changed as any
other. No token, an id that is not one and a level that is not one of the
eight spellings are each refused before anything is sent, saying `no token
configured`, `priority needs a task id` or `priority takes 1, 2, 3 or 4, or
p1 to p4, p1 the highest`, and a level with a word after it is no level. A
request that fails says `could not set the task's priority:` and the word
`status` would, or `refused (<Todoist's tag>)` for a command Todoist
refused, and exits 1, as `postpone`'s does; one that may have run -- no
answer, a 5xx, a 429 asked twice -- is queued. **Run**: the unit tests of
the level and the body, `tests/shell/test-cli.sh` with no token, and the
stand-in's cases of every spelling, a repeating task, each refusal with
nothing sent, a 400, a 401, a 403, a 404, a command refused, a 500 and no
answer queued, and a 429. **Read**: from the
reference's *Update Task*, that `priority` runs "from 1 (normal) to 4
(urgent)", that a field left out is kept ("Omit this field to keep it
unchanged"), and that the update answers 200 with the task. That the 4 it
calls urgent is the p1 Todoist's apps show is not said there, and stands on
the apps, where p1 is the most urgent of the four.

**`review` is every open task in the account.** It is what the shell's
review reads to find the overdue, the tasks never sorted, the ones too big
to do in one go, and those there twice: which is which is the shell's to
say, and this lists. It asks `GET /api/v1/tasks?limit=200`, then the same
with the `next_cursor` the last page gave as `cursor`, until a page gives
none, or an empty one, or 1000 tasks are held, five pages at most, so that
pages that come back short or empty with a cursor each time still end. A
page that fails fails the whole, since half the account would find a task's
twin missing, and the last good answer is served in its place. It prints
what `status` prints, every task it holds, so `count` is the number listed
and `overdue` the overdue among them, sorted as `matrix` sorts: by priority,
the highest first, then by day, the dated before the undated, then by
content. **Up to 1000 are listed, and a list of exactly 1000 may have been
cut**: a task past the fifth page is not in it, and nothing says which.
Kept as `review.json`. **Run**: the unit tests of the requests, the cursor,
each way the pages end, a failure on the second page, the bound, and the
order and the count over a thousand. `tests/shell/test-api.sh` runs it over
two pages with the cursor between them, the parents and the days made on two
clocks, a cursor on every page, empty pages, an empty cursor, a second page
refused and one not JSON, a refused token, and the last answer kept and
served.
**Read**: the cursor, `next_cursor` and a page of 200 at most, from the
reference's *Get Tasks*, which says a cursor is to be sent with the
parameters of the request that gave it.

**`subtask <parent-id> [--due <when>] <text...>` adds one task under
another.** The shell's review runs it for each step of a task it splits.
The text is the words after the id, joined by a space, as `postpone`'s are,
and is written as typed: a plain `POST /api/v1/tasks` with `{"content":
<text>, "parent_id": <id>}`, not Quick Add, so that `p1`, `#Name`, `@label`
or a date in a step's words stay words. `--due` takes `today`, `tomorrow`,
`next week` or a date from today on, `YYYY-MM-DD`, as one word or two, or as
`--due=<when>`, before the text or after it, and is sent as `due_date`.
Without it the subtask has no date, and `none` is not taken. Todoist puts a
subtask in its parent's project. The words are read from the command line in
the order typed, since the parser the other verbs share keeps a flag's words
among the text's. The answer is `{"ok": true, "id": <the new task's id>}`,
so that a split can be undone by deleting what it made. Where Todoist's
answer names no id `delete` could be given, or does not read, the task was
still made, and the answer is `{"ok": true, "message": "added: Todoist did
not say which task"}`, as `add` says a task it could not move. Refused
before anything is sent, in this order: `no token configured`, `subtask
needs a task id` for no id or a bad one, `subtask needs some text`, and
`subtask's --due takes today, tomorrow, next week, or a date from today on,
YYYY-MM-DD`, which a `--due` with no word after it, or given twice, is
refused with too. A request that fails says `could not add the subtask:`
and the word `status` would, and exits 1. **Run**: the unit tests of the
reading of the words, the day, the body, the request and the id.
`tests/shell/test-cli.sh` runs it with no token, and with a token, where each
refusal is shown to come before the program makes its client.
`tests/shell/test-api.sh` runs the body, each `--due`, words Quick Add would
read, each refusal with nothing sent, an answer naming no usable id, a 401, a
404, a 500, no answer and a 429. **Read**: the body's fields and that the answer is the task made, from
the reference's *Create Task*.

**`delete <id>` deletes a task, for good.** One `item_delete`, a Sync
command, queued where Todoist cannot be reached, as every change 1.2.0 sends
is; it was a `DELETE /api/v1/tasks/<id>` before. **A delete cannot be undone,
and Todoist deletes the task's subtasks with it.** Nothing here asks first
or keeps a copy: the shell holds a removal for a while before it runs the
verb, and that while is the undo. No token, and no id or a bad one, are
refused before anything is sent, saying `no token configured` or `delete
needs a task id`, and a request Todoist refuses says `could not delete the
task:` and the word `status` would, and exits 1. **Run**: the stand-in's
cases of the command, a 401, a 403, a 404, an answer that says nothing of
the command, which is queued, a 429 and each id refused with nothing sent.
**Read**: that the subtasks go with the task ("Delete a task and all its
sub-tasks"), from the reference's Sync *Delete tasks*.

**`edit <id>` changes a task**, any of its fields at once:

| Field | Takes | Sent as |
|---|---|---|
| `--content <words>` | the task's words, not empty | `content` |
| `--description <words>` | its description; empty takes it away | `description` |
| `--due <words>` | words Todoist's own parser reads, `every monday 9am` among them, or `none` | `due: {"string": <words>, "lang": "en"}`, or `due: null` |
| `--deadline <day>` | `YYYY-MM-DD`, or `none` | `deadline: {"date": <day>}`, or `deadline: null` |
| `--labels <names>` | names split by commas, or `none` | `labels`, the whole list, each name once; `[]` for `none` |
| `--priority <level>` | as `priority` takes it | `priority`, the API's number |
| `--project <id>` | a project's id | `item_move` to it |
| `--section <id>` | a section's id, or `none` for out of its section | `item_move` to it, or to the top of the task's own project |

Each field is `--<field> <value>`, which takes the word after it whatever it
is, a leading dash and all, or `--<field>=<value>`. Every field but the move
goes in one `item_update`; a move is one `item_move` after it, since the
reference's *Update a task* says an update does not move a task, and both go
in one request, by two UUIDs. A repeating date given as words is a new rule;
a date given otherwise would end the repetition, which is why `--due` takes
only words. `--project` and `--section` together are refused, but for
`--section none` beside a project, which is that project. `--section none`
alone reads the task first, from Todoist or offline from the copy, for the
project it stays in, and one in no section is sent nothing, `{"ok": true,
"message": "it is in no section"}`.

**`--stdin` reads the fields as one JSON object** on stdin, the same names
as keys: `{"content": "...", "description": "...", "labels": ["a b", "c"],
"priority": 1, "due": null}`. A null is `none` for `due`, `deadline`,
`labels` and `section`; `labels` may be a list, its names then holding
commas or anything else; `priority` a number. Words go on stdin and not on
the command line because a process's arguments are anybody's on the
machine to read, in `/proc/<pid>/cmdline` and in `ps`, and a task's words
are the account's. 64 KiB is read at most, as UTF-8. Every text is sent
inside the command's JSON as given, its ends trimmed for `content`, so a
newline or a quote in it is a newline or a quote and never another field.

Refused before anything is sent, saying so: no token; no id or a bad one,
`edit needs a task id`; a second word that is not a field, `edit takes one
task id; its words go in --content, or on stdin`; a flag `edit` does not
take, `edit does not take --<name>`; a field given twice, by flags or by a
flag and stdin; a field with no word after it; stdin that is not a JSON
object, or holds a key `edit` does not take; nothing to change; and each
field's value that is not one, in words that say what it takes. A request
that fails says `could not edit the task:` and the word `status` would, or
the refusal's tag, and where Todoist made the update and refused the move,
`, though 1 of its 2 changes were made`, since a batch is not one
transaction. **Run**: the unit tests of the words, of stdin and of every
field's reading, `tests/shell/test-cli.sh`'s thirty-odd refusals before the
client is made, and `tests/shell/test-offline.sh`'s commands sent, a newline
and an injected `"type"` in the words, a leading dash, the moves, a read for
`--section none`, `--stdin`, and a move refused. **Read**: the fields of
`item_update` and `item_move`, that a due's `string` is parsed with its
`lang`, that `due: null` takes a date away, and that `labels` replaces the
whole list, from the reference's Sync *Tasks* and *Due dates*; that
`deadline: null` clears one, from *Update Task*'s `deadline_date`, which
the Sync reference does not say of `deadline`.

**`comments <id>` lists a task's comments; `comment <id>` adds one.** Each
comment is `{id, content, posted_at, file_name}`: its words, Markdown and
all; when it was posted, as Todoist sends it, an instant in UTC,
`2026-12-03T22:30:00.000000Z`; and the name of a file attached to it, empty
where none is. The oldest first, a page of 200, deleted ones left out. Kept
as `comments-<id>.json` and served as a view is, and worked out offline from
the copy's comments. An id that is not one is `"no task"` or `"not a task
id"` in `error`, exit 0, as `project` says one. `comment` reads its words
from stdin, all of it, its ends trimmed and a newline inside it kept, and
refuses words on the command line for the reason `--stdin` is given above,
empty text, and more than Todoist's 15000 characters. It is one `note_add`
with a UUID and a `temp_id`, and the answer is `{"ok": true, "id": <the
comment's>}` from the answer's `temp_id_mapping`; queued, it has no id yet.
**Run**: the stand-in's cases of each. **Read**: the fields, from the
reference's *Get Comments* and Sync *Task comments*, and the 15000, from
*Create Comment*.

**`labels` and `sections [project-id]` are what an editor offers.** Each
label is `{id, name, color, favorite}`, the account's personal labels, a
page of 200, in Todoist's order: a label shared into a project by someone
else is not among them, though a task may carry it. Each section is `{id,
name, project_id}`, one project's where an id is given and every project's
where none is, a page of 200; an id that is not one is `"not a project id"`.
Kept as `labels.json`, `sections.json` and `sections-<id>.json`, served as
a view is, and worked out offline from the copy. **Run**: the stand-in's
cases of each. **Read**: the fields, from the reference's *Get Labels* and
*Get Sections*.

**`filter <query...>` is the tasks a Todoist filter finds.** The words after
the verb, joined by a space, as typed: `#Work & (p1 | @phone)`. One page of
200, every task of it, by day as `status` sorts, in `status`'s shape. The
query is Todoist's to read, in English, and one it cannot read is its 400,
said in `error` as `http 400`. No query, and one past Todoist's 1024
characters, are said in `error` with nothing sent. Kept as
`filter-<hash>.json`, by FNV-1a of the query, not the query, which is the
person's words; served stale as a view is, and never worked out from the
copy, since only Todoist reads its filters. A query is on the command line,
unlike a task's words; it is the shell's saved filter or what was typed
into a search. **Run**: the stand-in's cases of the request, the order, the
file's name, a query that begins with `--`, a 500 served stale, a 400, no
query and a long one. **Read**: the 1024, from the reference's *Get Tasks By
Filter*; and that `lang` names the language a query is written in.

**`schedule <id> <YYYY-MM-DDTHH:MM> <minutes>` puts a task in a time
block**, and `unschedule <id>` takes it out. A block is a start on this
machine's clock, `YYYY-MM-DDTHH:MM` or the same with a space for the `T`,
and a duration of 1 to 1440 minutes, a day being the most Todoist's own
apps set. It is sent as a floating time, `due: {"date":
"YYYY-MM-DDTHH:MM:00"}`, which is that time wherever the person is, and
`duration: {"amount": <minutes>, "unit": "minute"}`, in one `item_update`:
a task fixed to a zone becomes floating, since a block on a calendar is a
time on the clock it is drawn on. `unschedule` keeps the day the task falls
on by this machine's clock, `due: {"date": "YYYY-MM-DD"}`, a time fixed to a
zone among them, and sends `duration: null`; a task with a duration and no
time loses the duration alone, and one with neither is sent nothing, `{"ok":
true, "message": "it has no time"}`. Both read the task first, from Todoist,
or offline from the copy, where a task the copy does not hold is `could not
read the task: unreachable`, and both refuse a repeating task, `a repeating
task's date is its rule, so it is scheduled in Todoist`, since a date set
from a date "does not allow you to create recurring due dates". **Run**: the
unit tests of the start, the body and its undoing; `tests/shell/test-cli.sh`
over twelve ways a start or a length is refused; and
`tests/shell/test-offline.sh` over a block, a space for the `T`, a day's
block, a repeating task, a time and a duration taken away, a duration
alone, neither, a fixed time on a clock ten hours ahead, a task Todoist
does not have, and offline from the copy. **Read**: the floating date's
shape, from *Due dates*, and the duration's, from Sync *Tasks*.

## Offline

**The last good answer is kept, and shown marked.** Each answer `status`,
`upcoming`, `project`, `projects`, `matrix`, `calendar`, `review`,
`labels`, `sections`, `comments` and `filter` read from Todoist is kept as
it was printed, with `cached_at`, the moment it was read, under
`$XDG_CACHE_HOME/jayos-todoist/`, or `~/.cache/jayos-todoist/` where that is
unset or relative: one file a view, `status.json`, `upcoming-<days>.json`,
`project-<id>.json`, `projects.json`, `matrix-<days>.json`,
`calendar-<days>.json`, `review.json`, `labels.json`, `sections.json`,
`sections-<id>.json`, `comments-<id>.json` and `filter-<hash>.json`, each
0600 in a directory of 0700, which holds `due-soon`'s record, the copy and
the queue below beside them. There is a `comments-` file for each task whose
comments were read and a `filter-` one for each query asked, so a `sync` that
works takes away those of either that are more than 30 days old.
Where Todoist cannot be asked -- nothing answers, an answer is cut short or
is not JSON, as a captive portal's page is not, a 429 is asked twice, or a
5xx -- the view prints that answer again with `stale` true, `cached_at`
saying when it was read, and `error` saying why this one was not, so that a
reader that knows only the first five keys says the reason over the tasks,
as it always did. A refused token, and any other 4xx, are said as they are
with nothing served over them: the first needs the person, and a project
that is gone is not to be shown as if it were there. The file holds the
tasks' titles and nothing of the token, and is written beside its place and
renamed over it, so a reader never finds half of one. A link at the
directory's name, or a directory of another account's, is not used, and one
open to other accounts is closed to them. An answer is kept cut to its view's
length and served as it was read, counts and all: the marker is what says
how old it is. It is not tied to an account, so a token changed while
Todoist cannot be reached shows the last account's answer, marked, until
Todoist answers. **Run**: `tests/shell/test-api.sh` over each failure that
serves it and each that does not, the file's mode and contents, each view's
file, a link, an open directory, a relative `XDG_CACHE_HOME` and a file that
does not read; and the unit tests of which failures serve it.

**`sync` keeps a copy of the account, and a view is worked out from it
offline.** `sync` asks Todoist's Sync endpoint, `POST /api/v1/sync`, for
the tasks, projects, sections, labels and comments, `resource_types`
`["items","projects","sections","labels","notes"]`: the whole account the
first time, `sync_token` `*`, and after that what changed since the last
sync, by the `sync_token` the last one gave. Each object is kept whole, by
id, in `sync.json`, 0600, written beside its place, flushed to the disk and
renamed over it; an incremental answer puts in what it sends, and takes out
what it says is deleted, a task completed, and a project or a section
archived; a full one replaces it all. A token Todoist will not go on from,
answered with a 400, has the whole account asked for again, once, and an
answer with no `sync_token` changes nothing kept. Its answer is `{ok,
error, full, synced_at, tasks, sent, queued, dropped}`: whether it all
worked, why not in `status`'s words, whether Todoist sent the whole
account, when the copy was brought up to date, how many open tasks it
holds, how many queued changes Todoist made this time, how many are still
queued, and the changes Todoist refused (below). Exit 0 where `ok`, and 1
where not, as a change's failure exits. A caller runs it where `queued`
says changes are waiting, and now and then besides; the reference's
*Request limits* allows 1000 incremental syncs and 100 full ones a quarter
of an hour.

Where Todoist cannot be asked, as above, a view is the newer of its own
last answer and the view worked out from the copy: every task the copy
holds, with the queued changes made to them, chosen as Todoist's filter
would choose them -- today's and the overdue for `status`, the window for
`upcoming`, `matrix` and `calendar`, the project's for `project`, all of
them for `review` -- and counted, sorted and cut as an answer is. That
answer says `offline` true beside `stale`, and `cached_at` is when the copy
was synced. The newer, so that a copy synced a week ago is not shown over
the answer the bar read an hour ago, and the view's own answer, served as it
was, says `offline` false. `projects`, `labels`, `sections` and `comments`
are worked out the same way; `filter` never is, since only Todoist reads
its filters, and `search` and `due-soon` serve nothing offline, as before.
Every view says `synced_at`, when the copy was last synced, empty where it
never was, and every task view `queued`, how many commands wait to be sent:
one a change, but an `edit` that moves a task, which is two. **Run**: `tests/shell/test-offline.sh`
over a full and an incremental sync, every view offline, a 500 served from
the copy and a 401 not, which answer is newer, a token not gone on from,
an answer with no token, a refused token and no network; and the unit
tests of the merge, the order, what is gone and the moment read back.
**Read**: the endpoint, its form, `sync_token`, `full_sync` and the fields
that say an object is gone, from the reference's *Sync*.

**A change made offline is queued, and made once.** `complete`, `reopen`,
`priority`, `delete`, `edit`, `comment`, `schedule` and `unschedule` each
send Sync commands, each with a UUID made for it, and each change is
written to the queue, `queue.json`, 0600, flushed to the disk, before it is
sent, behind any change already waiting, under a lock every change and every
sync holds, `queue.lock`. The queue is then sent, in order, a hundred
commands and half a mebibyte a request at most, and each command Todoist
answers is taken out of it. A change that could not be sent -- nothing
answered, an answer cut short, a 429 asked twice, a 5xx, or an answer that
said nothing of it -- stays, and the answer is `{"ok": true, "queued": true,
"message": "kept on this machine: Todoist could not be reached, and it is
sent with the next sync"}`, exit 0, since it will be made, and a caller that
took it for a failure and made it again would make it twice. The next
change, or `sync`, sends it again by the same UUID, and Todoist does not run
a command a second time that has the UUID of one it ran (the reference's
*Command UUID*), so a change whose answer was lost on the way back, or whose
run was killed with the request out, is made once. A view read meanwhile,
from Todoist or from the copy, has the queued changes made to it, so far as
this program can make them: a close or a delete takes a task away with
every task under it, to any depth, but a close not one that repeats, which
Todoist moves on and whose subtasks stay, unless its date was taken off
first; an
update's fields are set, but for a date given as words, which only
Todoist's parser reads. `due-soon` reminds of none of a task closed
offline. 1000 changes waiting is the most kept, and one more is refused.

What Todoist refuses is said, not kept to be refused again: the server's
word stands. A change it refuses as it is made exits 1, `could not ...:
refused (<its error_tag>)`; one refused from the queue is written to
`dropped.json`, said on stderr, and listed by the next `sync` in `dropped`,
`{uuid, verb, task_id, error, at}`, once; a change made after it says
`<n> change(s) made earlier were refused by Todoist; sync says which` in
`message`. A request Todoist refuses whole, a 400 or another 4xx but a 401,
a 403 or a 429, ran none of its commands and will not if sent again (the
reference's *Batching commands*), so they are dropped, said the same way. A
refused token keeps the queue, since the person can put that right, and the
change that met it is taken out and fails, since queued it would be made
after an answer that said it was not. Where the queue cannot be kept -- the
cache directory is a link, or another account's -- a change is sent
without it, and one that cannot be sent fails, as before 1.2.0. A queue
that does not read is moved aside, `queue.json.unread-<seconds>`, and said,
never written over.

`postpone`, `add` and `subtask` are still sent as before, and not queued:
`postpone` reads the task to write its new day, `add` is Quick Add, which
has no command, and `subtask`'s answer is the id of the task it made, which
a split's undo deletes, and which a queued one would not have. **Run**:
`tests/shell/test-offline.sh` over a close and an edit queued and sent in
order by their UUIDs, a queue then empty and a sync that sends nothing, a
comment whose answer never came, a run killed with its request out, six
changes made at once, a refusal said once and a change made after one, a
refused token, a request refused whole, a queue that does not read and one
that cannot be kept; `tests/shell/test-api.sh` over each converted verb;
and the unit tests of the replay, the batches, the refusals and what a
change comes to. **Read**: that Todoist skips a command whose UUID it ran,
for at least fourteen days, that a batch is not one transaction, that a 5xx
leaves the commands before it made and a 400 none, the hundred commands a
request, and the 1 MiB a POST, from the reference's *Sync* and *Request
limits*. No test here has Todoist skip a UUID: the stand-in answers `ok` to
whatever it is sent, and what is held is that the same UUID is sent again,
never a new one.

## The token

The token is a bearer credential with full access to the account. It is read
from `~/.config/quickshell/todoist-token` first (`$XDG_CONFIG_HOME` where
set, and `QS_TODOIST_TOKEN_FILE` in place of the whole path), and from the
shell's `settings.json`, key `todoistToken`, only when the file is missing or
empty. The file can be `chmod 600`; the settings cannot be relied on to stay
private. `contract/runtime.txt` lists what is read.

It is **never printed**: `check` reports where it came from and how many
characters it has, not what it is, and no error path carries it. Where it
came from a file other accounts can read -- one made with `echo` or an
editor takes the umask's mode, 0644 on most machines -- `check` says so on
the lines after that, with the `chmod 600` that closes it. It travels in the
`Authorization` header and never in a URL, so nothing that formats a request
or an error can carry it out of the process. A `{:?}` of it prints
`Token(<redacted>)`. **Run**: the unit tests of the report, of the file's
mode at 0644, 0640, 0600 and 0400, and of the redaction,
`tests/shell/test-cli.sh`'s run of every verb with no token, and
`tests/shell/test-api.sh`, which reads the header each request carried,
looks for the token in every request's path and query and in everything the
program printed, after an answer and after each kind of failure, and runs
`check` over a token file at 0644 and at 0600.

## Requests

One host, `https://api.todoist.com/api/v1`, and a deadline of fifteen seconds
over the whole request, not each read, so a server that dribbles a byte a
second cannot hold the popup open. Todoist's reference gives fifteen seconds
as its own processing timeout for a standard request. A body is read up to
8 MiB. TLS is rustls over aws-lc-rs, which ureq's `rustls` feature makes its
crypto provider from ureq 3.6.0, with the web's certificate roots compiled
in; aws-lc-rs offers the hybrid post-quantum key exchange, X25519MLKEM768,
first, so a recording of what was said to Todoist is not opened by a key
exchange broken later. **Run**: the unit test that the code names one
Todoist host, and `cargo tree`, which names aws-lc-rs and no ring. **Read**:
the deadline and the TLS, from ureq's documentation and source, and the key
exchange's order, from rustls's.

**A 429 is waited on once.** Todoist answers 429 when an account has made
too many requests, with `Retry-After` in seconds. The request is sent once
more after that wait, and only where the wait and a second attempt fit inside
the fifteen seconds from the first request's start; a second 429, or a wait
that does not fit, is the 429 returned, which `status` reports as `http 429`.
A 429 is a request refused before it ran, so a close or an add sent again is
not one made twice. `Retry-After` in another form than whole seconds, or
missing, is read as one second, and any number of seconds is taken, so the
wait is added to the time already spent checked: one too large to add, as
u64's largest is after a first answer that took a second, is a wait that
does not fit, where the sum overflowed and the run ended on the panic.
**Run**: `tests/shell/test-api.sh`, over a wait of one second, a second 429,
a wait of thirty, a wait of u64's largest after a slow first answer, and a
close; and the unit tests of the budget. **Read**: that Todoist sends
`Retry-After` in seconds, from its reference's errors section.

**A stand-in, and nowhere else.** `JAYOS_TODOIST_API` points every request at
a stand-in Todoist, which is how `tests/shell/test-api.sh` runs each verb
through real HTTP. It is taken only as plain HTTP to `127.0.0.1`, `[::1]` or
`localhost`, with a port and a plain path: the token travels with every
request, and a value naming any other host would send it there. Anything else
is refused, said on stderr, and every request then fails as unreachable with
nothing sent; a proxy the environment names is not used for the stand-in,
since it would see the token. JayOS never sets it. **Run**:
`tests/shell/test-api.sh`, over a user name before the host, HTTPS, another
host and no port, each sending nothing; and the unit tests of what is taken.

## What has run, and what has only been read

Run here: `cargo test` (the program's unit tests and the copied `support`
modules'), `tests/shell/test-cli.sh`, `tests/shell/test-api.sh` and
`tests/shell/test-offline.sh` over the debug build, `tests/shell/test-packaging.sh`, and `tests/shell/test-check.sh`,
which runs `tools/check.sh`'s list of shell scripts, its ShellCheck step and
its crate step's Clippy against stand-ins. The stand-in,
`tests/shell/lib/stand-in-todoist.py`, answers what Todoist's API reference
says Todoist answers, so a case passing there says the program does what the
reference describes.

With Rust 1.100.1, the `rust-version` 1.100: `tools/check.sh` whole; Clippy
1.100 over every target with every warning an error, by hand, since
`tools/check.sh` ran no Clippy then, finding nothing; `cargo audit` finding
no advisory in Cargo.lock; `packaging/steps.sh`'s build and check over the
release build, whose NEEDED list is libc and libgcc_s, within what
depends= installs; and a mutation of each of six things the latest checks
exist to catch, every one caught: the Retry-After sum added plainly, a fixed
time moved with `to_offset`, `check`'s note on the token file's mode not
asked for and asked of other accounts' bits alone, and the release
workflow's `check` given a token that can write, and the workflow put back
as one job.

On 2026-12-06, with Clippy and ShellCheck added to `tools/check.sh`: the
check whole, exit 2, everything passing but its ShellCheck step, not
exercised since this container has no ShellCheck, and for the same reason
one case of `tests/shell/test-check.sh`; Clippy 1.100 in the crate step, over
every target with every warning an error, finding nothing;
`tests/shell/test-check.sh`, 24 cases passing; `tests/shell/test-release.sh`,
62, the workflow's ShellCheck step among them; and seventeen mutations of
`tools/check.sh`, each restored byte for byte and each failing
`tests/shell/test-check.sh`: Clippy without `-D warnings`; without
`--all-targets`; its findings passed; its absence said as an ok; it run
outside the build's RUSTFLAGS; no ShellCheck taken for a pass; its findings
passed; its refusals failed rather than not run; its severity at style; its
dataflow analysis put back; `-x` dropped; `-P SCRIPTDIR` dropped; a tree with
no scripts let through; the list cut to tracked files; its shebang test
narrowed; links read; and the step's call removed.

For 1.1.0's `matrix`, `calendar` and `priority`, with Rust 1.100.1:
`cargo test`, 92 passing, 72 of the program's, eleven of them the three
verbs', and 20 of `support`'s; `tests/shell/test-cli.sh`, 50, twelve of them
the three verbs'; `tests/shell/test-api.sh`, 237, seventy-three of them the
three verbs'; rustfmt's check and Clippy over every target with every
warning an error, finding nothing; and `tools/check.sh` whole, exit 0 with
no case left unexercised, in an Arch container with ShellCheck 0.12.0, which
found nothing at warning or above in the eleven scripts. The stand-in needed
nothing new: it answers whatever route a case's scenario names, the filter
and a task's update among them. Forty-two mutations of the three verbs and
of what they share with the others were made, each put back, and each was
caught by `cargo test`, `tests/shell/test-cli.sh` or
`tests/shell/test-api.sh`: each filter missing a part, three ways, or the
calendar's asking for `next 1 days`; the matrix dropping p3, keeping every
dated p4, keeping the undated p4, or keeping p4s alone; the calendar
dropping the overdue or ignoring the window's end; the window's end taken as
inside it; `upcoming` taking the overdue through the window it now shares;
each order turned or its keys swapped, six ways; each list cut to fifty, or
sorted by day; each kept under another name; each clamped at the other's
most, a window of none let through, and each default moved; a level of 0 or
5, or `pp1`, taken, and `P1` refused; the body sending the level as typed,
the scale off by one, or a date beside the priority; any id sent; a level
that is not one sent as p4; a failure exiting 0; the id refused before the
token; a word after the level dropped; the unknown verb's list without the
three; and the filter asked without `lang`.

For the rest of 1.1.0, `review`, `subtask`, `delete`, `postpone none`,
`parent_id`, `added` and the envelope's `id`, with Rust 1.100.1: `cargo
test` passed 106, 86 of them the program's, fourteen of those new, and 20 of
`support`'s. `tests/shell/test-cli.sh` passed 88, thirty-eight of them new,
and `tests/shell/test-api.sh` 324, eighty-seven of them new.
`tests/shell/test-packaging.sh` passed its 41 as it was, since no path the
package installs changed. rustfmt's check and Clippy over every target, with
every warning an error, found nothing, and `tools/check.sh` whole ended on
`ok, nothing to fix`, exit 0 with no case left unexercised, in an Arch
container with ShellCheck 0.12.0, which found nothing at warning or above in
the eleven scripts. The stand-in needed nothing new, since it already
answered a `DELETE`. Sixty-seven mutations of the new code were made in a
scratch copy, one at a time, each put back, and each was caught by `cargo
test`, `tests/shell/test-cli.sh`, `tests/shell/test-api.sh` or
`tools/contract.sh`. Four were of the two keys: each read from another key,
`added` read as the date in UTC, and the two put in the other order. Fifteen
were of `review`: no `limit` sent, no cursor sent or one under another name,
one page asked, fifty, or past a thousand held, the list not cut to the
thousand, an empty cursor taken for a page, a page that failed skipped, the
list sorted by day, cut to a page, kept as `status.json`, read from `items`,
held at 1200, or asked of the filter. Twenty-six were of `subtask`: the task
sent to Quick Add, without its parent or as `text`, its day sent as
`due_string` or not at all, `today` refused or `none` taken, `next week` not
joined, `--due=` not read, a second `--due` or one with no word let through,
other flags kept in the text, the text not trimmed, the verb taken as
argv's first word whatever it is, the words read through `Args`, the
refusals out of order three ways, any parent id sent, a failure exiting 0,
the reply without its id, an id `delete` could not be given printed, an
answer that does not read taken for a failure, and the reply's `id` renamed,
sent with `ok` false, or not read by `tools/contract.sh`. Seven were of
`delete`: sent as a GET or to the task's close, a failure exiting 0, any id
sent, the id refused before the token, its body parsed as JSON, and a 204
insisted on. Twelve were of `postpone none`: `none` not taken, taken in
lower case alone, `no date` taken beside it, sent without `due_lang` or as a
null `due`, a repeating task cleared, an undated one sent `no date` or
failed, the read skipped, a time fixed to a zone refused, the refusal not
naming `none`, and `postpone_date` reading it as today. Three were of the
dispatch: `review` dropped, `delete` put before `subtask`, and the three left
out of the unknown verb's list.

For 1.2.0, the nine verbs, the copy, the queue, the seven task keys and
`complete`, `reopen`, `priority` and `delete` as Sync commands, with Rust
1.100.1: `cargo test` passed 124, 104 of them the program's, eighteen
more than 1.1.0's, and 20 of `support`'s. `tests/shell/test-cli.sh` passed
168, eighty more; `tests/shell/test-api.sh` 329, its cases of the four
verbs rewritten for the commands they send; `tests/shell/test-offline.sh`,
new, 119; and `tests/shell/test-packaging.sh` its 41, over a `files.txt`
naming the eight new contract files. rustfmt's check and Clippy over every
target, with every warning an error, found nothing, and `tools/check.sh`
whole ended on `ok, nothing to fix`, exit 0 with no case left unexercised,
with ShellCheck 0.11.0, which found nothing at warning or above in the
twelve scripts. The stand-in learnt the Sync endpoint: a form's fields, and
an answer made from the commands sent, since a case cannot know the UUIDs
the program makes. Thirty mutations of the new code were made, one at a
time, each put back, and each was caught by `cargo test`,
`tests/shell/test-cli.sh`, `tests/shell/test-offline.sh` or
`tools/contract.sh` -- one, the reminders made from a view without the
queued changes, only once its case was added: an unanswered command taken
as done; a new UUID made each time a command is sent; a refused token
dropping the batch; a 400 keeping it; a full sync not clearing the copy; a
completed task kept in it; a repeating task closed away; `edit`'s level
sent as typed; a block in days; `unschedule` keeping the time; a change
queued that was never written down; a refused token queued; Todoist's
message repeated in a refusal; `--field=` not read; a hundred and one
commands a batch; a deadline's time kept; a duration in days read as
minutes; a view's `cached_at` read back as never; nothing written before a
change is sent; the copy served over a newer answer; no lock; the whole
account asked for every time; a token Todoist will not go on from not asked
again; a refusal not noted by `sync`; the refusals never cleared; the
queued changes not made to a view read now, or to the reminders;
`schedule` of a repeating task; `comment` taking its words from the command
line; and `sync` left out of the dispatch.

Read and not run: every request against Todoist itself, which no test here
makes, the six 1.1.0 verbs' and `postpone none`'s among them, the Sync
endpoint and every command 1.2.0 sends, and makepkg over either recipe.
That Todoist runs a command once by its UUID, that `due: null` and
`deadline: null` clear a date and a deadline in an `item_update`, that a
400 is how it refuses a sync token it will not go on from, and which
objects an incremental sync sends to say one is gone, stand on its
reference, read on 2026-12-19 as `openapi.json`, and on no answer of
Todoist's.
ShellCheck 0.12.0 has run over the scripts here since 1.0.1's last commit,
finding nothing at warning or above, where this said it had not run.
