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
| `complete <id>` | `POST /api/v1/tasks/<id>/close` | `{"ok": true}`, or `{"ok": false, "error": ...}` and exit 1 |
| `add [--project=<id>] <text...>` | `POST /api/v1/tasks/quick` with `{"text": ...}`, then `POST /api/v1/tasks/<new id>/move` with `{"project_id": ...}` where the text names no project | the same envelope, and `message` where the move did not happen |
| `search <term...>` | `GET /api/v1/tasks/filter?query=search: <term>&lang=en` | a list of tasks |
| `check` | what `status` asks | lines for a person, and exit 0 only when the token works |
| `upcoming [days]` | `GET /api/v1/tasks/filter?query=today \| next <days> days&lang=en&limit=200` | what `status` prints |
| `project <id>` | `GET /api/v1/tasks?project_id=<id>&limit=200` | what `status` prints |
| `projects` | `GET /api/v1/projects?limit=200` | `{configured, projects, error, stale, cached_at}` |
| `reopen <id>` | `POST /api/v1/tasks/<id>/reopen` | the envelope `complete` prints |
| `postpone <id> <when>` | `GET /api/v1/tasks/<id>`, then `POST /api/v1/tasks/<id>` with the new date, or with `{"due_string": "no date", "due_lang": "en"}` for `none` | the same envelope, and `message` where `none` found no date to take |
| `due-soon [minutes]` | `GET /api/v1/tasks/filter?query=today \| tomorrow&lang=en&limit=200` | what `status` prints, of the tasks due at a time in the next minutes not named before |
| `matrix [days]` | `GET /api/v1/tasks/filter?query=overdue \| today \| next <days> days \| p1 \| p2 \| p3&lang=en&limit=200` | what `status` prints, every task of the page, by priority |
| `calendar [days]` | `GET /api/v1/tasks/filter?query=overdue \| today \| next <days> days&lang=en&limit=200` | what `status` prints, every task of the page, by day and time |
| `priority <id> <level>` | `POST /api/v1/tasks/<id>` with `{"priority": 5 - level}` | the envelope `complete` prints |
| `review` | `GET /api/v1/tasks?limit=200`, then the same with `&cursor=<next_cursor>`, five pages at most | what `status` prints, up to 1000 tasks, by priority |
| `subtask <parent-id> [--due <when>] <text...>` | `POST /api/v1/tasks` with `{"content": ..., "parent_id": ...}`, and `"due_date"` where `--due` is given | `{"ok": true, "id": <the new task's>}`, or `message` in place of `id` where Todoist names none, or the failure `complete` prints |
| `delete <id>` | `DELETE /api/v1/tasks/<id>` | the envelope `complete` prints |

`contract/verbs.txt` lists them, made from the dispatch in `main()`.
`contract/status-keys.txt`, `task-keys.txt`, `projects-keys.txt` and
`project-keys.txt` list the keys, made from the structs that print them, and
`reply-keys.txt` the envelope's, made from the functions of
`src/support/emit.rs` that print it. The envelope's keys print in
serde_json's order, which is the alphabet's: `{"id":"n9","ok":true}`. A
reader reads them by name.

A task is `{id, content, priority, due, url, day, time, recurring,
project_id, parent_id, added}`, the first five as the shell has always read
them. `due` is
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

**A close can be undone, and a task moved to another day.** `reopen` opens a
closed task again, which is what the popup's Undo runs in the seconds after
a close. A repeating task is not closed by a close but moved to its next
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

**An id is letters, digits, `_` and `-`.** A task's id goes into the
request's path, so `complete`, `reopen`, `postpone`, `priority` and `delete`
refuse one with a `/`, a `?` or anything else before anything is sent:
`../projects` would otherwise ask Todoist for another path, with the token.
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
`POST /api/v1/tasks/<id>`: `p1` is sent as 4. Every task this program prints
keeps the API's number in its `priority` key, as it always has. The task is
not read first, as `postpone` reads it: an update that names its priority
alone leaves its date as it was, so a repeating task is changed as any
other. No token, an id that is not one and a level that is not one of the
eight spellings are each refused before anything is sent, saying `no token
configured`, `priority needs a task id` or `priority takes 1, 2, 3 or 4, or
p1 to p4, p1 the highest`, and a level with a word after it is no level. A
request that fails says `could not set the task's priority:` and the word
`status` would, and exits 1, as `postpone`'s does. **Run**: the unit tests
of the level and the body, `tests/shell/test-cli.sh` with no token, and the
stand-in's cases of every spelling, a repeating task, each refusal with
nothing sent, a 404, a 500, a 401, no answer and a 429. **Read**: from the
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

**`delete <id>` deletes a task, for good.** One `DELETE /api/v1/tasks/<id>`,
which Todoist answers with 204 and nothing else. The status is the whole
answer, so a status below 400 is `{"ok": true}` whatever body came with it.
**A delete cannot be undone, and Todoist deletes the task's subtasks with
it.** Nothing here asks first or keeps a copy: the shell holds a removal for
a while before it runs the verb, and that while is the undo. No token, and
no id or a bad one, are refused before anything is sent, saying `no token
configured` or `delete needs a task id`, and a request that fails says
`could not delete the task:` and the word `status` would, and exits 1.
**Run**: the unit test of the request, the command line with no token and
with a token, and the stand-in's cases of the request, a 200 with a body and
one not JSON, a 404, a 401, a 403, a 500, no answer, a 429 and each id
refused with nothing sent. **Read**: the 204, and that the subtasks go with
the task ("Delete a task and all of its subtasks"), from the reference's
*Delete Task*.

## Offline

**The last good answer is kept, and shown marked.** Each answer `status`,
`upcoming`, `project`, `projects`, `matrix`, `calendar` and `review` read
from Todoist is kept as it was printed, with `cached_at`, the moment it was
read, under `$XDG_CACHE_HOME/jayos-todoist/`, or `~/.cache/jayos-todoist/`
where that is unset or relative: one file a view, `status.json`,
`upcoming-<days>.json`, `project-<id>.json`, `projects.json`,
`matrix-<days>.json`, `calendar-<days>.json` and `review.json`, each 0600 in
a directory of 0700,
which holds `due-soon`'s record beside them.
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

**A change made offline is not queued.** `complete`, `add`, `reopen`,
`postpone`, `priority`, `subtask` and `delete` that cannot reach Todoist
fail, and say so, rather than being kept to send later. A write that failed may still have run, since a deadline that
passed after the request went says nothing of whether Todoist acted on it,
and the REST endpoints these verbs use have nothing that makes sending one
again safe: Todoist's reference says the API ignores `X-Request-Id`, and
that a retry runs once only as a Sync command, by its command UUID. A close
sent twice moves a repeating task on by two dates, and an add or a subtask
sent twice makes two tasks. A priority set twice is the same priority, but one queued
while the network was down could land after a change the person has made in
Todoist since, and undo it. Queuing safely would mean making every change a second
way, through Sync commands whose UUIDs are kept until they are answered, for
the minutes a network is down. **Read**: the reference's *Request IDs* and
*Command UUID*.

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
modules'), `tests/shell/test-cli.sh` and `tests/shell/test-api.sh` over the
debug build, `tests/shell/test-packaging.sh`, and `tests/shell/test-check.sh`,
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

Read and not run: every request against Todoist itself, which no test here
makes, the six 1.1.0 verbs' and `postpone none`'s among them, and makepkg
over either recipe.
ShellCheck 0.12.0 has run over the scripts here since 1.0.1's last commit,
finding nothing at warning or above, where this said it had not run.
