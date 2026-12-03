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
| `status` | `GET /api/v1/tasks/filter?query=today \| overdue&lang=en` | `{configured, count, overdue, tasks, error}` |
| `complete <id>` | `POST /api/v1/tasks/<id>/close` | `{"ok": true}`, or `{"ok": false, "error": ...}` and exit 1 |
| `add <text...>` | `POST /api/v1/tasks/quick` with `{"text": ...}` | the same envelope |
| `search <term...>` | `GET /api/v1/tasks/filter?query=search: <term>&lang=en` | a list of tasks |
| `check` | what `status` asks | lines for a person, and exit 0 only when the token works |

`contract/verbs.txt` lists them, made from the dispatch in `main()`, and
`contract/status-keys.txt` and `contract/task-keys.txt` list the keys, made
from the two structs that print them. A task is `{id, content, priority, due,
url}`: `due` is Todoist's `due.date`, a day or a day and a time, and empty for
a task with none.

**`status` exits 0 even when it failed.** The shell polls it and reads
`error` out of the document: `"unauthorised"` for a 401 or 403, `"http
<code>"` for another status, and `"unreachable"` for a network that did not
answer or a body that would not parse. A non-zero exit would tell a poller
nothing it does not already have. **Run**: `tests/shell/test-cli.sh` with no
token, and the unit tests of the error's words.

**The count is everything due, and the list is twenty.** `count` and
`overdue` count every task the filter matched; `tasks` holds the first twenty
by due date, then priority, then content. A task is overdue when its due date
is before today in the local time zone, so an evening's task is not red for
anyone west of Greenwich. **Run**: the unit tests.

**`add` lands in today.** Text with no word that reads as a date --
`today`, `tomorrow`, a weekday, a month, `next `, `in `, `at `, `am`, `pm`
or `/`, matched as substrings -- gets ` today` appended, so a quick add lands
in the view the shell shows. Todoist's own Quick Add parser does the rest:
`p1`, `#Project`, `@label` and natural-language dates are parsed by the
server, as typing them into Todoist would. **Run**: the unit tests of the
hint. **Read**: what Quick Add parses, from the API reference's *Quick Add*.

## The token

The token is a bearer credential with full access to the account. It is read
from `~/.config/quickshell/todoist-token` first (`$XDG_CONFIG_HOME` where
set, and `QS_TODOIST_TOKEN_FILE` in place of the whole path), and from the
shell's `settings.json`, key `todoistToken`, only when the file is missing or
empty. The file can be `chmod 600`; the settings cannot be relied on to stay
private. `contract/runtime.txt` lists what is read.

It is **never printed**: `check` reports where it came from and how many
characters it has, not what it is, and no error path carries it. It travels
in the `Authorization` header and never in a URL, so nothing that formats a
request or an error can carry it out of the process. A `{:?}` of it prints
`Token(<redacted>)`. **Run**: the unit tests of the report and the
redaction, and `tests/shell/test-cli.sh`'s run of every verb with no token.

## Requests

One host, `https://api.todoist.com/api/v1`, and a deadline of fifteen seconds
over the whole request, not each read, so a server that dribbles a byte a
second cannot hold the popup open. A body is read up to 8 MiB. TLS is
rustls, with the certificate roots compiled in. **Run**: the unit test that
the code names one Todoist host. **Read**: the rest, from ureq's
documentation.

## What has run, and what has only been read

Run here: `cargo test` (the program's unit tests and the copied `support`
modules'), `tests/shell/test-cli.sh` over the debug build, and
`tests/shell/test-packaging.sh`. Read and not run: every request against
Todoist itself, which no test here makes, and makepkg over either recipe.
