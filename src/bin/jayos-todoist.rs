//! Todoist, for the top bar.
//!
//!     jayos-todoist status              JSON: configured, count, overdue, tasks
//!     jayos-todoist complete <task-id>  close a task
//!     jayos-todoist search <term...>    matching tasks, as JSON
//!     jayos-todoist add <text...>       create one through Quick Add
//!     jayos-todoist check               report whether the token works
//!     jayos-todoist upcoming [days]     the next days' tasks, as status prints
//!     jayos-todoist project <id>        one project's tasks, as status prints
//!     jayos-todoist projects            the account's projects
//!     jayos-todoist reopen <task-id>    open a closed task again
//!     jayos-todoist postpone <task-id> <tomorrow | next week | none | YYYY-MM-DD>
//!     jayos-todoist due-soon [minutes]  timed tasks due in the next minutes,
//!                                       each named once, for reminders
//!     jayos-todoist add --project=<id> <text...>   into a project, where the
//!                                       text names none
//!     jayos-todoist matrix [days]       every task due by the days ahead, or
//!                                       p1 to p3 whenever, as status prints
//!     jayos-todoist calendar [days]     the overdue, today's and the days
//!                                       ahead's, as status prints
//!     jayos-todoist priority <task-id> <1-4 | p1-p4>   p1 the highest
//!     jayos-todoist review              every open task, up to 1000, as
//!                                       status prints
//!     jayos-todoist subtask <parent-id> [--due <when>] <text...>
//!                                       one task under another, its id said
//!     jayos-todoist delete <task-id>    delete a task and its subtasks, for
//!                                       good
//!     jayos-todoist edit <task-id> [--content <words>] [--description <words>]
//!                       [--due <words | none>] [--deadline <YYYY-MM-DD | none>]
//!                       [--labels <a,b | none>] [--priority <1-4 | p1-p4>]
//!                       [--project <id>] [--section <id | none>] [--stdin]
//!                                       change a task; --stdin reads the
//!                                       fields as a JSON object
//!     jayos-todoist comments <task-id>  a task's comments
//!     jayos-todoist comment <task-id>   add one, its text on stdin
//!     jayos-todoist labels              the account's personal labels
//!     jayos-todoist sections [project]  one project's sections, or all
//!     jayos-todoist filter <query...>   the tasks a Todoist filter finds, as
//!                                       status prints
//!     jayos-todoist schedule <task-id> <YYYY-MM-DDTHH:MM> <minutes>
//!                                       put a task in a time block
//!     jayos-todoist unschedule <task-id>   its day kept, its block taken away
//!     jayos-todoist sync                send the queued changes, and bring
//!                                       the copy on this machine up to date
//!
//! Configured by `todoistToken` in settings.json, or by a token file at
//! ~/.config/quickshell/todoist-token (which takes precedence).
//!
//! `JAYOS_TODOIST_API` points every request at a stand-in Todoist on this
//! machine instead, for tests/shell/test-api.sh; `loopback_base` says what it
//! takes and why nothing else.
//!
//! The token is a bearer credential with full read/write access to your Todoist
//! account. Two things follow from that:
//!
//!   It is read from a file first. settings.json is world-readable in a normal
//!   home directory and is copied around by the installer's merge step; a token
//!   file can be chmod 600 and is never touched by any of that.
//!
//!   It is never printed. `check` reports whether it works, not what it is, and
//!   no error path includes the token in its message. It travels in a header
//!   and never in a URL, so nothing that formats a request or an error can
//!   carry it out of this process.
//!
//! Tasks shown by `status` are those due today or overdue, which is what a
//! badge on a top bar is for -- a count of everything in the account would be
//! a number that never changes and tells you nothing.
//!
//! WHAT THE CALLERS READ
//!
//! JayOS's top bar, Todoist popup and page, launcher and reminders run this
//! command, and its matrix, calendar and review from 1.1.0, and read what
//! contract/ lists and nothing else: the verbs, the keys of each document and
//! of each task and project in it, and the envelope `complete`, `add`,
//! `reopen`, `postpone`, `priority`, `subtask` and `delete` print, which the
//! popup reads to say a change that did not happen. contract/README.md says
//! which file holds which, and tools/contract.sh makes them from this code.
//!
//! The last good answer of each view is kept, 0600, under
//! `$XDG_CACHE_HOME/jayos-todoist`, and printed marked `stale` when Todoist
//! cannot be asked; `keep` and `passing` say what is kept and when it is
//! served. Nothing of the token is in it. Beside them, `sync` keeps a copy
//! of the account, which a view is worked out from offline, marked
//! `offline`, and the changes made while Todoist could not be reached wait
//! in a queue, each a Sync command with a UUID, sent in order by the next
//! change or sync: `commit` and `replay` say how a change is made once.
//!
//! `status` exits zero even when it failed. That is not an oversight in the
//! port: the QML polls it on a timer and reads `error` out of the document, and
//! a non-zero exit would tell it nothing it does not already have.

use jayos_todoist::support::cli::{self, Args};
use jayos_todoist::support::{emit, paths};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant, SystemTime};
use time::{Date, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};

/// The unified API, and the only one.
///
/// Todoist moved from rest/v2 to api/v1, and this kept rest/v2 as a fallback
/// while it still answered. It does not: every request to it got
/// 410 and "This endpoint is deprecated." So the fallback did harm and no good.
/// A v1 failure was retried against a host that could only refuse it, and its
/// 410 was reported in place of v1's own status. An unreachable network was
/// waited on for a second TIMEOUT. A close also gave v1's task id to a host
/// whose ids were another kind.
const BASE_V1: &str = "https://api.todoist.com/api/v1";

/// Identifies us to Todoist. Kept verbatim from the Python: a client that
/// changes its name every release is one nobody can rate-limit fairly.
const USER_AGENT: &str = "quickshell-todoist/1.0";

/// The Python's `TIMEOUT = 15`, with one difference worth stating: `timeout=`
/// there bounded each socket operation, and this bounds the whole request. A
/// server that accepts the connection and then dribbles out one byte a second
/// satisfies a per-operation timeout forever, and this runs on the path a
/// widget takes to open.
const TIMEOUT: Duration = Duration::from_secs(15);

/// A refusal to hold an unbounded response in memory because a server said to.
/// A day's tasks are a few kilobytes.
const MAX_BODY: u64 = 8 * 1024 * 1024;

/// How many tasks reach the widget. Both `status` and `search` sliced to this.
const MAX_TASKS: usize = 20;

/// How many tasks `upcoming` and `project` list. More than the bar's twenty: a
/// week, or a project, holds more than a day does, and the popup scrolls.
const MAX_LISTED: usize = 50;

/// The page a request asks for, Todoist's largest. Its default is fifty, and
/// a count of what is due made from a page of fifty stops at fifty.
const PAGE: &str = "200";

/// How many tasks `matrix` and `calendar` list: the whole page. The matrix
/// sorts every task it is given into a quadrant, and the calendar marks
/// every day a task falls on, so a task cut from the list would be one
/// missing from a quadrant or a day, where `status` and `upcoming` only
/// scroll. PAGE, as a number; a unit test holds the two to each other.
const MAX_PAGE: usize = 200;

/// How many tasks `review` holds and lists: five pages of MAX_PAGE.
///
/// The review looks across the whole account for what was never sorted and
/// what is there twice, so it asks for every open task, page after page. A
/// bound, because an account's tasks are the person's to make and a
/// cursor followed without one could hold the popup for as many pages as
/// Todoist will give; a thousand is more open tasks than a review can be
/// walked through, and a list of exactly this many may have been cut.
const MAX_REVIEW: usize = 1000;

/// The longest window `upcoming` and `matrix` look ahead, in days: four
/// weeks.
const MAX_DAYS: i64 = 28;

/// The window `calendar` looks ahead where none is given: six weeks, the
/// forty-two days a month drawn in six rows of seven holds.
const CALENDAR_DAYS: i64 = 42;

/// The longest window `calendar` looks ahead: ninety-two days, the most
/// three months in a row hold. Bounded, as `upcoming`'s is, so that the page
/// of 200 is spent on the months a calendar shows and not on next year's.
const MAX_CALENDAR_DAYS: i64 = 92;

// ── the token ────────────────────────────────────────────────────────────────

/// The API token.
///
/// A newtype with no `Display` and a `Debug` that redacts, so a `{:?}` added
/// later while debugging cannot put a full-access bearer credential into a log
/// or -- worse -- into an error message that reaches stdout.
struct Token(String);

impl Token {
    fn header(&self) -> String {
        format!("Bearer {}", self.0)
    }

    /// Characters, not bytes: `check` reports the length as a person counts it
    /// when comparing against what they pasted.
    fn len_chars(&self) -> usize {
        self.0.chars().count()
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

/// The token file, which takes precedence over the setting.
///
/// `QS_TODOIST_TOKEN_FILE` overrides it, which is how a second copy of the tree
/// is run against a different account without touching the installed one. An
/// empty value is left alone rather than treated as unset, because the Python
/// passed it to `Path()` and the read simply failed -- falling through to
/// settings.json, which is what an empty override should do.
fn token_file_path() -> PathBuf {
    match env::var_os("QS_TODOIST_TOKEN_FILE") {
        Some(value) => PathBuf::from(value),
        None => paths::config_root().join("quickshell/todoist-token"),
    }
}

/// settings.json, with the same `QS_SETTINGS` override the shell scripts honour.
///
/// The default comes from `paths`, which resolves the shell directory the way
/// Paths.qml and paths.sh do -- so a tree installed somewhere unusual is read
/// from where the shell actually wrote it, rather than from the hardcoded
/// ~/.config/quickshell the Python assumed.
fn settings_file_path() -> PathBuf {
    match env::var_os("QS_SETTINGS") {
        Some(value) => PathBuf::from(value),
        None => paths::settings_path(),
    }
}

/// The API token, from the token file or settings.json.
fn token() -> Option<Token> {
    // A file first: it can be chmod 600, and settings.json cannot be relied
    // upon to stay private.
    if let Ok(text) = fs::read_to_string(token_file_path()) {
        let value = text.trim();
        if !value.is_empty() {
            return Some(Token(value.to_string()));
        }
    }

    let text = fs::read_to_string(settings_file_path()).ok()?;
    let settings: Value = serde_json::from_str(&text).ok()?;
    let value = settings_token(&settings);
    if value.is_empty() {
        None
    } else {
        Some(Token(value))
    }
}

/// `todoistToken` out of a parsed settings document.
///
/// Split out from the file read so it can be tested without a home directory.
/// The coercion is the Python's `str(... or "")`: a missing key, a null and a
/// `false` all mean "not configured" rather than a token spelled "None", and a
/// number -- which is a mistake, but a mistake someone has made in a settings
/// file -- is sent as its digits so the API can reject it, exactly as before.
fn settings_token(settings: &Value) -> String {
    match settings.get("todoistToken") {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => {
            // Zero is falsy in Python, so `or ""` made it mean "not set".
            if n.as_f64() == Some(0.0) {
                String::new()
            } else {
                n.to_string()
            }
        }
        _ => String::new(),
    }
}

// ── requests ─────────────────────────────────────────────────────────────────

/// What went wrong, in the three shapes the Python distinguished -- because the
/// fallback to the older host caught two of them and not the third. The
/// fallback is gone (BASE_V1 says why); `check` still names each shape.
#[derive(Debug)]
enum ReqError {
    /// urllib's `HTTPError`: the server answered with a status. 401 and 403
    /// mean the token; anything else means Todoist is having a bad day, and
    /// the two are reported differently.
    Http(u16),
    /// urllib's `URLError`, raised while connecting or sending: DNS, a refused
    /// connection, TLS, a connect timeout. The only network failure the Python
    /// retried against the v2 host, as this once did.
    Unreachable(&'static str),
    /// A failure after the response headers arrived: the body did not finish,
    /// or would not parse. The Python caught neither `IncompleteRead` nor
    /// `json.loads`' `ValueError` where it caught `URLError`, so neither
    /// retried -- both propagated to the caller as "unreachable".
    BadBody(&'static str),
}

impl ReqError {
    /// The word `check` prints after "unreachable:". The Python printed the
    /// exception's class name; these are the names it would have printed for
    /// the same failures.
    fn kind(&self) -> &'static str {
        match self {
            ReqError::Http(_) => "HTTPError",
            ReqError::Unreachable(kind) | ReqError::BadBody(kind) => kind,
        }
    }
}

/// A stand-in Todoist's address, from `JAYOS_TODOIST_API`, where it is one
/// this program will send the token to.
///
/// The token travels with every request, so the override is held to this
/// machine: plain HTTP to 127.0.0.1, [::1] or localhost, with a port, and a
/// path of plain characters after it. That is what tests/shell/test-api.sh
/// needs to run every verb through real HTTP against a stand-in, and nothing
/// more: a value that named any other host -- a typo, or a variable set by
/// something that wanted the credential -- would send a full-access token
/// wherever it pointed. `None` refuses the value, and `Api` then sends
/// nothing at all.
fn loopback_base(value: &str) -> Option<String> {
    let rest = ["http://127.0.0.1:", "http://[::1]:", "http://localhost:"]
        .iter()
        .find_map(|prefix| value.strip_prefix(prefix))?;
    let port_len = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (port, path) = rest.split_at(port_len);
    // A port, then nothing or a path: an `@` straight after the port would
    // make everything before it a user name and the host whatever follows.
    if port.is_empty() || port.len() > 5 || !(path.is_empty() || path.starts_with('/')) {
        return None;
    }
    if !path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b)) {
        return None;
    }
    Some(value.trim_end_matches('/').to_string())
}

/// Where requests go, and the client that sends them.
///
/// Every request this program makes goes through here, so the deadline, the
/// statuses and the one retry a 429 earns are the same for every verb.
struct Api {
    /// `None` when `JAYOS_TODOIST_API` was set to something `loopback_base`
    /// refused: every request then fails as unreachable, unsent.
    base: Option<String>,
    agent: ureq::Agent,
}

impl Api {
    fn new() -> Api {
        let (base, loopback) = match env::var_os("JAYOS_TODOIST_API") {
            None => (Some(BASE_V1.to_string()), false),
            Some(value) => match loopback_base(&value.to_string_lossy()) {
                Some(base) => (Some(base), true),
                None => {
                    eprintln!(
                        "jayos-todoist: JAYOS_TODOIST_API is not http:// to 127.0.0.1, [::1] or \
                         localhost with a port, so nothing is sent"
                    );
                    (None, false)
                }
            },
        };
        // Statuses as answers rather than errors, so that a 429's
        // Retry-After can be read before the response is let go.
        let mut config =
            ureq::Agent::config_builder().timeout_global(Some(TIMEOUT)).http_status_as_error(false);
        if loopback {
            // A stand-in on this machine is reached directly. HTTP_PROXY
            // names a proxy for the network, and sending the token through
            // one to reach 127.0.0.1 would show it to the proxy.
            config = config.proxy(None);
        }
        Api { base, agent: config.build().new_agent() }
    }

    fn url(&self, path: &str) -> Result<String, ReqError> {
        match &self.base {
            Some(base) => Ok(format!("{base}{path}")),
            None => Err(ReqError::Unreachable("URLError")),
        }
    }

    /// GET a path with query parameters, and parse what comes back.
    fn get(&self, path: &str, tok: &Token, params: &[(&str, &str)]) -> Result<Value, ReqError> {
        let url = self.url(path)?;
        let mut response = with_retry(|remaining| {
            let mut request = self
                .agent
                .get(&url)
                .header("Authorization", tok.header())
                .header("User-Agent", USER_AGENT);
            for (key, value) in params {
                request = request.query(*key, *value);
            }
            request.config().timeout_global(Some(remaining)).build().call()
        })?;
        read_json(&mut response)
    }

    /// POST a path, with a JSON body or none, and hand back the response
    /// unread: whether its body matters is the caller's to say.
    fn post(
        &self,
        path: &str,
        tok: &Token,
        body: Option<&Value>,
    ) -> Result<ureq::http::Response<ureq::Body>, ReqError> {
        let url = self.url(path)?;
        with_retry(|remaining| {
            let request = self
                .agent
                .post(&url)
                .header("Authorization", tok.header())
                .header("User-Agent", USER_AGENT)
                .config()
                .timeout_global(Some(remaining))
                .build();
            match body {
                Some(body) => request.send_json(body),
                None => request.send_empty(),
            }
        })
    }

    /// POST a form to a path, and parse what comes back: the Sync API's
    /// one endpoint, which its reference says takes
    /// `application/x-www-form-urlencoded`, its `commands` and
    /// `resource_types` each a field of JSON.
    fn post_form(&self, path: &str, tok: &Token, form: &[(&str, &str)]) -> Result<Value, ReqError> {
        let url = self.url(path)?;
        let mut response = with_retry(|remaining| {
            self.agent
                .post(&url)
                .header("Authorization", tok.header())
                .header("User-Agent", USER_AGENT)
                .config()
                .timeout_global(Some(remaining))
                .build()
                .send_form(form.iter().copied())
        })?;
        read_json(&mut response)
    }
}

/// Send a request, and once more after a 429 where the wait fits.
///
/// Todoist answers 429 when an account has made too many requests, with
/// Retry-After saying how long to wait. One retry, and only where the wait and
/// a second attempt fit inside TIMEOUT from the first request's start: the
/// bar's poll and the popup wait on this, and TIMEOUT is what they were
/// promised. A second 429, or a wait that does not fit, is the 429 returned.
/// A 429 is a request refused before it ran, so a write sent again is not a
/// write made twice.
fn with_retry(
    mut attempt: impl FnMut(Duration) -> Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<ureq::http::Response<ureq::Body>, ReqError> {
    let started = Instant::now();
    let first = attempt(TIMEOUT).map_err(classify)?;
    if first.status().as_u16() != 429 {
        return answered(first);
    }
    let wait = retry_after(first.headers().get("retry-after").and_then(|v| v.to_str().ok()));
    let Some(remaining) = retry_budget(wait, started.elapsed()) else {
        eprintln!(
            "jayos-todoist: Todoist asked for a wait of {}s, past the request's deadline",
            wait.as_secs()
        );
        return answered(first);
    };
    drop(first);
    thread::sleep(wait);
    answered(attempt(remaining).map_err(classify)?)
}

/// A status of 400 or more is the request refused, with that status.
fn answered(
    response: ureq::http::Response<ureq::Body>,
) -> Result<ureq::http::Response<ureq::Body>, ReqError> {
    match response.status().as_u16() {
        code if code >= 400 => Err(ReqError::Http(code)),
        _ => Ok(response),
    }
}

/// How long a 429's Retry-After asks for: whole seconds, the form Todoist
/// sends, and one second where it is missing or in another form.
fn retry_after(header: Option<&str>) -> Duration {
    Duration::from_secs(header.and_then(|v| v.trim().parse().ok()).unwrap_or(1))
}

/// The deadline left for a retry after `wait`, where a second attempt still
/// has a second of it, from a first request that took `elapsed`.
///
/// `wait` is whatever whole seconds the server's Retry-After said, and
/// added plainly to `elapsed`, one near u64's limit overflowed the sum,
/// which panics -- and the release build aborts on a panic -- so a header
/// ended the run, and the bar's poll with it, with nothing printed. Added
/// checked, a wait that cannot be added is one that does not fit.
fn retry_budget(wait: Duration, elapsed: Duration) -> Option<Duration> {
    elapsed
        .checked_add(wait)
        .and_then(|spent| TIMEOUT.checked_sub(spent))
        .filter(|left| *left >= Duration::from_secs(1))
}

/// Split the failures `call()` reports into the two the Python told apart.
///
/// A status is not among them: the agent hands statuses back as responses,
/// and `answered` reads them.
fn classify(error: ureq::Error) -> ReqError {
    let kind = if matches!(error, ureq::Error::Timeout(_)) { "TimeoutError" } else { "URLError" };
    // Stderr, never stdout: the caller is parsing stdout as JSON, and this
    // line is for the person running the helper in a terminal.
    eprintln!("jayos-todoist: request failed: {error}");
    ReqError::Unreachable(kind)
}

/// Read a response body and parse it as JSON.
///
/// An empty body is `null`, as the Python's `json.loads(body) if body.strip()
/// else None` was -- Todoist answers a close with 204 and nothing at all.
fn read_json(response: &mut ureq::http::Response<ureq::Body>) -> Result<Value, ReqError> {
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        // As the Python's decode(..., errors="replace") was: one bad byte in a
        // task's title is not a reason to show nothing.
        .lossy_utf8(true)
        .read_to_string()
        .map_err(|e| {
            eprintln!("jayos-todoist: could not read the response: {e}");
            ReqError::BadBody(if matches!(e, ureq::Error::Timeout(_)) {
                "TimeoutError"
            } else {
                "IncompleteRead"
            })
        })?;

    if body.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&body).map_err(|e| {
        eprintln!("jayos-todoist: the response was not JSON: {e}");
        ReqError::BadBody("JSONDecodeError")
    })
}

// ── tasks ────────────────────────────────────────────────────────────────────

/// Only the fields the widget renders.
///
/// The field order is the order the Python's dict literal had, and it is worth
/// keeping: nothing iterates a task object today, but a diff against the
/// Python's output is how this port is checked.
///
/// The five keys the Python printed come first, as they were; the six after
/// them were added since, each after the last, and a reader that knows only
/// the five reads the same five it always did. Read back from the cache, a
/// key missing from an older file is its default.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Task {
    id: String,
    content: String,
    /// Todoist's API's scale, 4 for p1, the highest, down to 1 for p4, as
    /// the shell has always read it; `api_priority` turns a level to it.
    priority: i64,
    due: String,
    url: String,
    /// The day the task falls on, `YYYY-MM-DD`, on this machine's clock, and
    /// empty for a task with no date. `upcoming` heads its days with it,
    /// and `calendar` is the days it marks.
    day: String,
    /// The time it is due, `HH:MM` on this machine's clock, and empty for a
    /// task due on a day rather than at a time.
    time: String,
    /// Whether its date repeats. Closing a repeating task moves it to its
    /// next date rather than closing it, so the popup offers no undo for one,
    /// and `postpone` refuses one.
    recurring: bool,
    project_id: String,
    /// The task this one is a subtask of, and empty for one at the top.
    /// What a split into subtasks made is told apart by it, and so is a step
    /// of a task from a second copy of that task.
    parent_id: String,
    /// The day the task was made, `YYYY-MM-DD` on this machine's clock, as
    /// `day` is, and empty where Todoist gives none. A task's age is what
    /// tells one never sorted from one made this morning.
    added: String,
    /// The task's description, as written, and empty where it has none.
    description: String,
    /// The names of its labels, in Todoist's order.
    labels: Vec<String>,
    /// The section it is in, and empty for one in no section.
    section_id: String,
    /// The rule of a repeating date, Todoist's `due.string`, `every monday
    /// 9am`, and empty where the date does not repeat: what an editor shows
    /// in place of a date that is not one day.
    recurrence: String,
    /// How long it takes, in minutes, and 0 for no duration: with a time,
    /// the block a calendar draws. A duration Todoist keeps in days is that
    /// many days of minutes.
    duration: i64,
    /// The day it must be done by, `YYYY-MM-DD`, and empty for none. A
    /// deadline is a day and never a time, and never repeats.
    deadline: String,
    /// How many comments it has, counted from the copy `sync` keeps, with
    /// those still queued, and 0 where no copy holds the task's. Todoist's
    /// own count, `note_count`, is deprecated, and always 0.
    comment_count: usize,
}

/// Tasks due today or overdue.
///
/// The filter is evaluated by Todoist, not here: it understands the account's
/// timezone and recurrence rules, which reimplementing would get subtly wrong
/// for anyone not in UTC.
fn fetch_tasks(api: &Api, tok: &Token, offset: UtcOffset) -> Result<Vec<Task>, ReqError> {
    fetch_tasks_with(offset, |path, params| api.get(path, tok, params))
}

/// The one request `fetch_tasks` makes, through `get`, so that a test can
/// count it.
///
/// Every failure is returned as it came: BASE_V1 says why there is no host to
/// fall back to.
fn fetch_tasks_with(
    offset: UtcOffset,
    get: impl FnOnce(&str, &[(&str, &str)]) -> Result<Value, ReqError>,
) -> Result<Vec<Task>, ReqError> {
    fetch_filter_with("today | overdue", offset, get)
}

/// A page of the tasks a Todoist filter finds, through `get`, each with the
/// day and time it falls on a clock `offset` from UTC. Every view that asks
/// a filter asks it here, so that each asks it the one way.
fn fetch_filter_with(
    query: &str,
    offset: UtcOffset,
    get: impl FnOnce(&str, &[(&str, &str)]) -> Result<Value, ReqError>,
) -> Result<Vec<Task>, ReqError> {
    // `query`, not `filter`, and `lang` alongside it.
    //
    // v1's filter endpoint takes ?query=...&lang=en. It was once written as
    // ?filter=, the v2 spelling: v1 would have rejected every request, the
    // fallback onto v2 would have masked it, and the widget
    // would have worked while never once using the endpoint it claimed to.
    //
    // `limit`, so that the count is of everything due rather than of
    // Todoist's default page of fifty.
    let data = get("/tasks/filter", &[("query", query), ("lang", "en"), ("limit", PAGE)])?;
    Ok(normalise(task_array(&data, &["results", "items"]), offset))
}

/// The task array out of whatever the endpoint returned.
///
/// v1 wraps the list in `{"results": [...]}`; `items` is the sync API's
/// spelling, which the Python also allowed for. A bare array, which v2
/// returned, is still read as the list: no host answers with one now, and
/// refusing it would only turn a shape nobody sends into an empty widget.
///
/// `keys` is in preference order and a key that is present but null wins
/// anyway, as `data.get("results", data.get("items", []))` did -- it falls
/// through on a missing key, not on a null one. Either way the result is no
/// tasks, which is the same answer by a shorter route.
fn task_array<'a>(data: &'a Value, keys: &[&str]) -> &'a [Value] {
    let value = if data.is_object() {
        match keys.iter().find_map(|key| data.get(*key)) {
            Some(value) => value,
            None => return &[],
        }
    } else {
        data
    };
    value.as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// Only the fields the widget renders, with the day and time each falls on
/// a clock `offset` from UTC: `Clock`'s, read before any request.
fn normalise(raw: &[Value], offset: UtcOffset) -> Vec<Task> {
    raw.iter()
        .filter(|t| t.is_object())
        .map(|t| {
            // `due` is an object for a dated task, and absent or null for an
            // undated one. The Python's `t.get("due") or {}` collapsed both
            // to no date, which is what the empty string here means.
            let due = match t.get("due") {
                Some(due @ Value::Object(_)) => Some(due),
                _ => None,
            };
            let date = due.map(|d| text_of(d.get("date"))).unwrap_or_default();
            let (day, time) = day_and_time(&date, offset);
            Task {
                id: text_of(t.get("id")),
                content: text_of(t.get("content")),
                priority: priority_of(t.get("priority")),
                due: date,
                // Todoist marks overdue only by comparing dates; the API does
                // not flag it, so the filter having matched plus a date
                // before today is what identifies one -- see `is_overdue`.
                url: text_of(t.get("url")),
                day,
                time,
                recurring: due.and_then(|d| d.get("is_recurring")) == Some(&Value::Bool(true)),
                project_id: text_of(t.get("project_id")),
                // Null for a task at the top, which text_of makes empty.
                parent_id: text_of(t.get("parent_id")),
                // An instant in UTC, `2026-12-03T22:30:00.000000Z`, which
                // falls on the day the clock here says, as a fixed due time
                // does: a task made at half past eight one morning in Sydney
                // was made that day, not the evening before.
                added: day_and_time(&text_of(t.get("added_at")), offset).0,
                description: text_of(t.get("description")),
                labels: labels_of(t.get("labels")),
                section_id: text_of(t.get("section_id")),
                recurrence: match due {
                    Some(d) if d.get("is_recurring") == Some(&Value::Bool(true)) => {
                        text_of(d.get("string"))
                    }
                    _ => String::new(),
                },
                duration: minutes_of(t.get("duration")),
                // A day, and nothing else: whatever follows ten characters
                // is not a deadline's.
                deadline: t
                    .get("deadline")
                    .and_then(|d| d.get("date"))
                    .and_then(|d| parse_due_date(&text_of(Some(d))))
                    .map(date_text)
                    .unwrap_or_default(),
                comment_count: 0,
            }
        })
        .collect()
}

/// A task's label names: the strings of its `labels`, and none where it has
/// no list.
fn labels_of(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|names| names.iter().map(|n| text_of(Some(n))).filter(|n| !n.is_empty()).collect())
        .unwrap_or_default()
}

/// A duration in minutes: Todoist's `{"amount": 15, "unit": "minute"}`, or
/// `day`, a day of minutes for each. 0 for none, and for an amount or a
/// unit that is not one, which Todoist's reference says it never sends.
fn minutes_of(value: Option<&Value>) -> i64 {
    let Some(duration) = value.filter(|d| d.is_object()) else {
        return 0;
    };
    let amount = match duration.get("amount") {
        Some(Value::Number(n)) => n.as_i64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    };
    let Some(amount) = amount.filter(|a| *a > 0) else {
        return 0;
    };
    match text_of(duration.get("unit")).as_str() {
        "minute" => amount,
        "day" => amount.checked_mul(24 * 60).unwrap_or(0),
        _ => 0,
    }
}

/// When a due date falls on a clock `offset` from UTC: the day, and the time
/// where it has one.
///
/// Todoist sends three shapes (its reference's *Due dates*): a day,
/// `2026-12-04`; a floating time, `2026-12-04T09:30:00`, which is half past
/// nine wherever the person is; and a fixed one, `2026-12-03T22:30:00Z`, an
/// instant in UTC, which is half past nine the next morning in Sydney and
/// still the evening before in London. The first two are read as written, and
/// the third is moved to the offset, so that a task fixed to another zone
/// falls on the day the clock here says.
///
/// No date that parses is no day, and a time that does not parse is a day
/// with no time: either way the task still lists, as one with less to say.
///
/// A fixed time the offset would carry past the last day `time` holds, the
/// end of 9999, is read as written. Moved with `to_offset`, which panics
/// outside that range -- and the release build aborts on a panic -- one task
/// Todoist sent with such a date ended every view that listed it, the bar's
/// count among them, with nothing printed.
fn day_and_time(due: &str, offset: UtcOffset) -> (String, String) {
    let Some(date) = parse_due_date(due) else {
        return (String::new(), String::new());
    };
    let Some(clock) = parse_clock(due) else {
        return (date_text(date), String::new());
    };
    if !due.ends_with('Z') {
        return (date_text(date), hh_mm(clock));
    }
    match PrimitiveDateTime::new(date, clock).assume_utc().checked_to_offset(offset) {
        Some(local) => (date_text(local.date()), hh_mm(local.time())),
        None => (date_text(date), hh_mm(clock)),
    }
}

/// The `HH:MM:SS` after a due value's `T`, where it has one.
fn parse_clock(due: &str) -> Option<Time> {
    let chars: Vec<char> = due.chars().collect();
    if chars.get(10) != Some(&'T') || chars.get(13) != Some(&':') || chars.get(16) != Some(&':') {
        return None;
    }
    let field = |at: usize| -> Option<u8> {
        let text: String = chars.get(at..at + 2)?.iter().collect();
        if text.bytes().all(|b| b.is_ascii_digit()) {
            text.parse().ok()
        } else {
            None
        }
    };
    Time::from_hms(field(11)?, field(14)?, field(17)?).ok()
}

fn date_text(date: Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), u8::from(date.month()), date.day())
}

fn hh_mm(clock: Time) -> String {
    format!("{:02}:{:02}", clock.hour(), clock.minute())
}

/// A string field.
///
/// The Python only coerced the id -- `str(t.get("id", ""))`, because the older
/// API sent it as a number -- and passed content and url through untouched, so
/// a non-string there would have reached the widget as a non-string. Typing all
/// three here is what makes the sort and the overdue test total functions, and
/// every caller already reads them as strings.
fn text_of(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// Todoist's priority, 4 (urgent) down to 1 (none).
///
/// The Python's `int(t.get("priority", 1) or 1)`: missing, null and zero all
/// mean 1, because the popup colours the checkbox by this and there is no
/// colour for "absent".
///
/// Differs from the Python in one case that cannot happen today: a priority
/// that is a non-numeric string raised there, which `status` reported as
/// "unreachable" and blanked the whole list over one bad field. Here it falls
/// back to 1.
fn priority_of(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Number(n)) => {
            let p = n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(1);
            if p == 0 {
                1
            } else {
                p
            }
        }
        Some(Value::String(s)) => s.trim().parse().ok().filter(|p| *p != 0).unwrap_or(1),
        _ => 1,
    }
}

/// The `priority` Todoist's API stores for the level a person sees, p1 to
/// p4: 4 for p1, the highest, down to 1 for p4, none.
///
/// The two scales run opposite ways, and a task printed here keeps the
/// API's in its `priority` key, as it always has, while `priority` takes
/// the level as Todoist's own apps name it, so that `p1` typed is p1 set.
/// One function between them, so that the verb that sets a priority and the
/// matrix that reads one cannot each turn the scale its own way.
fn api_priority(level: i64) -> i64 {
    5 - level
}

/// The local clock: its offset from UTC, and today's date by it.
///
/// Today on this machine's clock, as `date.today()` in the Python was: a task
/// due today becomes overdue at local midnight, and using UTC would paint an
/// evening's tasks red for everyone west of Greenwich. `now` is the same
/// reading, which `cached_at` and `due-soon`'s window are said against.
///
/// READ ONCE, FIRST THING IN `main`, before any request. `current_local_offset`
/// refuses to answer while the process has more than one thread -- time
/// 0.3.55's src/sys/refresh_tz/unix.rs asks num_threads first, since another
/// thread could be changing TZ under the read -- and this process has a second
/// one after a request has looked up a host name. ureq 3.6.0 resolves a name
/// on a thread of its own whenever the request has a deadline
/// (src/unversioned/resolver.rs, `resolve_async`), every request here has one,
/// and a lookup that outlives its deadline leaves that thread running for
/// good. Read after a request, the offset fell back to UTC whenever the thread
/// was still alive, saying nothing, and a morning in Sydney counted
/// yesterday's tasks as due today. UTC is still the answer where the offset
/// cannot be read at all, which with one thread is a machine whose zone
/// cannot be determined.
#[derive(Debug, Clone, Copy)]
struct Clock {
    offset: UtcOffset,
    today: Date,
    now: OffsetDateTime,
}

impl Clock {
    fn read() -> Clock {
        let offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
        let now = OffsetDateTime::now_utc().to_offset(offset);
        Clock { offset, today: now.date(), now }
    }
}

/// Whether the day a task falls on is before today.
///
/// The day, not the first ten characters of `due`: for a time fixed to
/// another zone those are the day in UTC, and a task due at nine this morning
/// in Sydney is due on yesterday's date there.
fn is_overdue(task: &Task, today: Date) -> bool {
    match parse_due_date(&task.day) {
        Some(day) => day < today,
        None => false,
    }
}

/// The `YYYY-MM-DD` at the front of a due value.
///
/// Todoist sends a plain date for a dated task and a full timestamp for one
/// with a time, so this reads the first ten characters and ignores the rest --
/// characters, not bytes, because the Python sliced a str.
///
/// Anything that is not three dash-separated numbers making a real date is no
/// date at all, which is the Python's `except ValueError: return False`: an
/// unparseable due date must not make a task look overdue.
fn parse_due_date(due: &str) -> Option<Date> {
    let head: String = due.chars().take(10).collect();
    let mut fields = head.split('-');
    let (year, month, day) = (fields.next()?, fields.next()?, fields.next()?);
    // Exactly three, as the Python's tuple unpack required. A leading dash
    // gives four and is not a date.
    if fields.next().is_some() {
        return None;
    }
    Date::from_calendar_date(
        year.parse().ok()?,
        Month::try_from(month.parse::<u8>().ok()?).ok()?,
        day.parse().ok()?,
    )
    .ok()
}

/// How a view orders its tasks before it cuts them to its length.
type Order = fn(&Task, &Task) -> Ordering;

/// Due date first, priority second: `status`, `upcoming` and `project`.
///
/// These were the other way round once, which buries an overdue p4 below a p1
/// due later today -- the opposite of useful. Todoist's own clients sort by
/// date. Undated tasks sort last, since "9999" is
/// after any real date.
fn by_day(a: &Task, b: &Task) -> Ordering {
    due_sort_key(a)
        .cmp(&due_sort_key(b))
        .then_with(|| b.priority.cmp(&a.priority))
        .then_with(|| a.content.cmp(&b.content))
}

/// Priority first, highest first, then the day, dated before undated:
/// `matrix`.
///
/// The other way round from `by_day`, since the matrix's quadrants are
/// priorities and a day is only a hint within one: read in this order, each
/// quadrant's tasks come together, the soonest first.
fn by_priority(a: &Task, b: &Task) -> Ordering {
    b.priority
        .cmp(&a.priority)
        .then_with(|| due_sort_key(a).cmp(&due_sort_key(b)))
        .then_with(|| a.content.cmp(&b.content))
}

/// The day, then within it the tasks due on the day before those due at a
/// time, the times in order, then the most urgent of a time first: `calendar`.
///
/// A day's own tasks lead because they are the day's whole; a time is a
/// moment in it. An empty `time` sorts before any `HH:MM`, which is how the
/// first comes before the second.
fn by_time(a: &Task, b: &Task) -> Ordering {
    due_sort_key(a)
        .cmp(&due_sort_key(b))
        .then_with(|| a.time.cmp(&b.time))
        .then_with(|| b.priority.cmp(&a.priority))
        .then_with(|| a.content.cmp(&b.content))
}

fn due_sort_key(task: &Task) -> String {
    if task.day.is_empty() {
        "9999".to_string()
    } else {
        task.day.clone()
    }
}

// ── status ───────────────────────────────────────────────────────────────────

/// What TopBar.qml and TodoistPopup.qml parse. Field order as the Python
/// printed it.
///
/// `upcoming`, `project`, `due-soon`, `matrix`, `calendar` and `review` print
/// the same object, so that the popup reads each of its views one way, the
/// reminders theirs, and the matrix, the calendar and the review theirs.
///
/// The two keys after `error` were added since, and say whether the tasks
/// are the last good answer rather than this one. A stale answer keeps
/// `error` as the reason Todoist could not be asked: a reader that knows
/// only the five keys says that reason, as it always did, over the tasks it
/// is given, and the setup's check that the token works is not answered by
/// a copy.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Status {
    configured: bool,
    count: usize,
    overdue: usize,
    tasks: Vec<Task>,
    error: String,
    /// The tasks, counts and all, are the last good answer, as it was read:
    /// Todoist could not be asked, and `error` says why.
    stale: bool,
    /// When a stale answer was read from Todoist, RFC 3339 on this machine's
    /// clock, to the second; empty for an answer read now.
    cached_at: String,
    /// The tasks were worked out on this machine, from the copy `sync`
    /// keeps with the queued changes made to it, since Todoist could not be
    /// asked: `stale` is true beside it, and `cached_at` is when the copy
    /// was synced. False for a view's own last answer, served as it was.
    offline: bool,
    /// When the copy on this machine was last synced with Todoist, RFC 3339
    /// as `cached_at` is, and empty where it never has been.
    synced_at: String,
    /// How many commands are kept on this machine, waiting to be sent, one
    /// for each change but an `edit` that moves a task, which is two: a
    /// caller that sees more than none runs `sync` when it can.
    queued: usize,
}

/// The `error` string for a failed request.
///
/// Three values, and the popup branches on the first: "unauthorised" gets
/// "the token was rejected", anything else non-empty gets "Todoist is
/// unreachable". Being offline is not a configuration problem, so it does not
/// get the "no API token" message, which nothing done here would answer.
fn status_error(error: &ReqError) -> String {
    match error {
        ReqError::Http(401) | ReqError::Http(403) => "unauthorised".to_string(),
        ReqError::Http(code) => format!("http {code}"),
        _ => "unreachable".to_string(),
    }
}

/// Tasks as a view prints them: put in `order`, counted, and cut to `max`.
///
/// Counted over everything given, not over what is sent: the badge says how
/// much is due, and truncating the list must not quietly change the number
/// next to the icon. Where `max` is MAX_PAGE, as `matrix`'s and
/// `calendar`'s is, nothing a page holds is cut, and the count is the
/// number listed; so too where it is MAX_REVIEW, which `review`'s fetch
/// holds no more than.
fn view(mut tasks: Vec<Task>, today: Date, max: usize, order: Order) -> Status {
    tasks.sort_by(order);
    let count = tasks.len();
    let overdue = tasks.iter().filter(|t| is_overdue(t, today)).count();
    tasks.truncate(max);
    Status { configured: true, count, overdue, tasks, ..Status::default() }
}

/// Print a view: the tasks `fetch` finds, with the changes still queued
/// made to them, kept under `kept_as` as the last good answer; or, where
/// Todoist could not be asked, the newer of the view's last good answer
/// and the view `offline` makes of the copy `sync` keeps; or why it found
/// none.
///
/// `offline` is the view's own choice of tasks, made of every task the copy
/// holds, as Todoist's filter would have made it: `None` for a view whose
/// filter this program cannot read, `filter`'s, which serves only its last
/// answer. The newer of the two, since a copy last synced a week ago is
/// not to be shown over the answer the bar read an hour ago.
fn print_view(
    max: usize,
    order: Order,
    clock: Clock,
    kept_as: &str,
    fetch: impl FnOnce(&Api, &Token) -> Result<Vec<Task>, ReqError>,
    offline: Option<&dyn Fn(Vec<Task>) -> Vec<Task>>,
) -> ExitCode {
    let Some(tok) = token() else {
        return emit::json(&Status::default());
    };
    let here = Local::read();
    let marked =
        |status: Status| Status { synced_at: here.synced_at(), queued: here.queue.len(), ..status };
    match fetch(&Api::new(), &tok) {
        Ok(tasks) => {
            let shown = marked(view(here.applied(tasks, clock.offset), clock.today, max, order));
            keep(kept_as, &shown, clock.now);
            emit::json(&shown)
        }
        Err(error) => {
            let reason = status_error(&error);
            let kept = served::<Status>(kept_as, &error);
            let copy = here.copy.as_ref().filter(|_| passing(&error));
            let worked_out = copy.zip(offline).filter(|(copy, _)| {
                kept.as_ref().is_none_or(|(_, kept_at)| copy.synced_unix >= *kept_at)
            });
            if let Some((copy, choose)) = worked_out {
                let tasks = choose(here.applied(copy.tasks(clock.offset), clock.offset));
                let shown = view(tasks, clock.today, max, order);
                return emit::json(&marked(Status {
                    error: reason,
                    stale: true,
                    cached_at: copy.synced_at.clone(),
                    offline: true,
                    ..shown
                }));
            }
            match kept {
                Some((last, _)) => emit::json(&marked(Status {
                    configured: true,
                    error: reason,
                    stale: true,
                    offline: false,
                    ..last
                })),
                None => emit::json(&marked(Status {
                    configured: true,
                    error: reason,
                    ..Status::default()
                })),
            }
        }
    }
}

fn cmd_status(clock: Clock) -> ExitCode {
    // Today's and the overdue: every dated task before tomorrow.
    let end = clock.today.next_day();
    let offline = move |tasks: Vec<Task>| -> Vec<Task> {
        tasks.into_iter().filter(|t| falls_before(t, end)).collect()
    };
    print_view(
        MAX_TASKS,
        by_day,
        clock,
        "status.json",
        |api, tok| fetch_tasks(api, tok, clock.offset),
        Some(&offline),
    )
}

// ── upcoming ─────────────────────────────────────────────────────────────────

/// The tasks of the next `days` days, today the first of them, each with the
/// day it falls on.
///
/// Overdue tasks are left to `status`: the popup's Today view lists them, and
/// listing them again here would put last week at the top of next week. So
/// are undated ones, which fall on no day.
fn cmd_upcoming(days: i64, clock: Clock) -> ExitCode {
    let days = window_days(days, MAX_DAYS);
    let offline = move |tasks: Vec<Task>| within_days(tasks, clock.today, days);
    print_view(
        MAX_LISTED,
        by_day,
        clock,
        &format!("upcoming-{days}.json"),
        |api, tok| fetch_upcoming_with(clock, days, |path, params| api.get(path, tok, params)),
        Some(&offline),
    )
}

/// The days a window looks ahead: those asked, from one to `most`. A window
/// of none would ask Todoist for nothing, and the most keeps a page of 200
/// to the days a view shows.
fn window_days(days: i64, most: i64) -> i64 {
    days.clamp(1, most)
}

/// The filter that finds the next `days` days.
///
/// Todoist's `next N days`, with today joined to it: whether `next N days`
/// counts today is not something its reference says, and asking for today as
/// well means the answer holds the whole window either way.
/// `within_days` then keeps exactly the window, whatever the filter's edges.
fn upcoming_query(days: i64) -> String {
    if days <= 1 {
        "today".to_string()
    } else {
        format!("today | next {days} days")
    }
}

fn fetch_upcoming_with(
    clock: Clock,
    days: i64,
    get: impl FnOnce(&str, &[(&str, &str)]) -> Result<Value, ReqError>,
) -> Result<Vec<Task>, ReqError> {
    let tasks = fetch_filter_with(&upcoming_query(days), clock.offset, get)?;
    Ok(within_days(tasks, clock.today, days))
}

/// The day after the last of the `days` days that begin `today`, which a
/// window's days fall before; `None` past the last day the clock holds.
fn window_end(today: Date, days: i64) -> Option<Date> {
    today.checked_add(time::Duration::days(days))
}

/// Whether a task falls on a day before `end`: one of the window that ends
/// there, or an earlier one, which is overdue. An undated task falls on no
/// day, and a window with no end, past the clock's last day, holds none, as
/// `within_days` holds none of it.
fn falls_before(task: &Task, end: Option<Date>) -> bool {
    match (parse_due_date(&task.day), end) {
        (Some(day), Some(end)) => day < end,
        _ => false,
    }
}

/// The tasks that fall on today or one of the `days - 1` days after it.
fn within_days(tasks: Vec<Task>, today: Date, days: i64) -> Vec<Task> {
    let end = window_end(today, days);
    tasks.into_iter().filter(|t| falls_before(t, end) && !is_overdue(t, today)).collect()
}

// ── matrix ───────────────────────────────────────────────────────────────────

/// The tasks an Eisenhower matrix sorts: every open task due by the end of
/// the next `days` days, the overdue among them, and every one marked p1, p2
/// or p3 whenever it falls, or on no day.
///
/// The matrix's quadrants are priorities, so a task the person marked
/// important belongs in it whatever its date; a date only says how urgent.
/// A p4 task with no date, or due past the window, is the backlog, and is
/// left out. Which quadrant a task goes in is the shell's to say: this
/// lists, and `priority` sets.
///
/// Every one the page holds is listed, by priority, the highest first.
fn cmd_matrix(days: i64, clock: Clock) -> ExitCode {
    let days = window_days(days, MAX_DAYS);
    let offline = move |tasks: Vec<Task>| in_matrix(tasks, clock.today, days);
    print_view(
        MAX_PAGE,
        by_priority,
        clock,
        &format!("matrix-{days}.json"),
        |api, tok| fetch_matrix_with(clock, days, |path, params| api.get(path, tok, params)),
        Some(&offline),
    )
}

/// The filter that finds the matrix's tasks: the calendar's days, and the
/// three priorities above none, whenever they fall.
fn matrix_query(days: i64) -> String {
    format!("{} | p1 | p2 | p3", calendar_query(days))
}

fn fetch_matrix_with(
    clock: Clock,
    days: i64,
    get: impl FnOnce(&str, &[(&str, &str)]) -> Result<Value, ReqError>,
) -> Result<Vec<Task>, ReqError> {
    let tasks = fetch_filter_with(&matrix_query(days), clock.offset, get)?;
    Ok(in_matrix(tasks, clock.today, days))
}

/// Of `tasks`, those the matrix sorts: each above p4, and each p4 that falls
/// before the window's end. Kept here as `within_days` keeps `upcoming`'s,
/// so that the list is exactly the matrix's whatever Todoist's `next N days`
/// takes its edges to be.
fn in_matrix(tasks: Vec<Task>, today: Date, days: i64) -> Vec<Task> {
    let end = window_end(today, days);
    tasks.into_iter().filter(|t| t.priority >= api_priority(3) || falls_before(t, end)).collect()
}

// ── calendar ─────────────────────────────────────────────────────────────────

/// The tasks a calendar marks on its days: the overdue, today's, and those
/// of the days after it to the end of the next `days` days, each with the
/// day and the time it falls on, by day.
///
/// The overdue are listed, where `upcoming` leaves them to `status`: a
/// calendar marks the days already gone that still hold a task. Every one
/// the page holds is listed, since a task cut from the list is a day left
/// unmarked.
fn cmd_calendar(days: i64, clock: Clock) -> ExitCode {
    let days = window_days(days, MAX_CALENDAR_DAYS);
    let offline = move |tasks: Vec<Task>| in_calendar(tasks, clock.today, days);
    print_view(
        MAX_PAGE,
        by_time,
        clock,
        &format!("calendar-{days}.json"),
        |api, tok| fetch_calendar_with(clock, days, |path, params| api.get(path, tok, params)),
        Some(&offline),
    )
}

/// The filter that finds the calendar's tasks: the overdue, and the days
/// `upcoming_query` finds, today joined to them for the reason it says.
fn calendar_query(days: i64) -> String {
    format!("overdue | {}", upcoming_query(days))
}

fn fetch_calendar_with(
    clock: Clock,
    days: i64,
    get: impl FnOnce(&str, &[(&str, &str)]) -> Result<Value, ReqError>,
) -> Result<Vec<Task>, ReqError> {
    let tasks = fetch_filter_with(&calendar_query(days), clock.offset, get)?;
    Ok(in_calendar(tasks, clock.today, days))
}

/// Of `tasks`, those that fall before the window's end, the overdue among
/// them: exactly the calendar's, whatever the filter's edges.
fn in_calendar(tasks: Vec<Task>, today: Date, days: i64) -> Vec<Task> {
    let end = window_end(today, days);
    tasks.into_iter().filter(|t| falls_before(t, end)).collect()
}

// ── review ───────────────────────────────────────────────────────────────────

/// Every open task in every project, for a review of the whole account: the
/// overdue, the tasks never sorted, the ones too big to do in one go, and
/// those there twice. Which is which is the shell's to say: this lists.
///
/// Up to MAX_REVIEW, sorted as `matrix` sorts, by priority, then day, the
/// undated last, so that the shell finds a duplicate's twin and a big task's
/// steps in one ordered list; `count` is the number listed. Kept as
/// `review.json` and served stale as the other views are.
fn cmd_review(clock: Clock) -> ExitCode {
    // Every open task the copy holds, cut to the review's thousand by the
    // view, as the pages are.
    let offline = |tasks: Vec<Task>| tasks;
    print_view(
        MAX_REVIEW,
        by_priority,
        clock,
        "review.json",
        |api, tok| fetch_review_with(clock.offset, |path, params| api.get(path, tok, params)),
        Some(&offline),
    )
}

/// The account's open tasks, a page of 200 at a time through `get`, each
/// next page asked with the `next_cursor` the last one gave, until one
/// gives none or MAX_REVIEW are held: five pages at most, whatever a page
/// holds, so that pages that came back short or empty with a cursor each
/// time still end.
///
/// A page that fails fails the whole: the review looks for what is there
/// twice, and half the account would find a task's twin missing and call
/// it unique. The views' last good answer is served in its place.
fn fetch_review_with(
    offset: UtcOffset,
    mut get: impl FnMut(&str, &[(&str, &str)]) -> Result<Value, ReqError>,
) -> Result<Vec<Task>, ReqError> {
    let mut tasks = Vec::new();
    let mut cursor = String::new();
    for _ in 0..MAX_REVIEW / MAX_PAGE {
        // The same parameters on every page, the cursor beside them: the
        // reference's *Get Tasks* says a cursor is used with the parameters
        // of the request that gave it.
        let mut params = vec![("limit", PAGE)];
        if !cursor.is_empty() {
            params.push(("cursor", cursor.as_str()));
        }
        let data = get("/tasks", &params)?;
        tasks.extend(normalise(task_array(&data, &["results"]), offset));
        cursor = text_of(data.get("next_cursor"));
        if cursor.is_empty() || tasks.len() >= MAX_REVIEW {
            break;
        }
    }
    // A page longer than asked for is not Todoist's, but the bound is the
    // list's and not the requests', so that `count` is the number listed.
    tasks.truncate(MAX_REVIEW);
    Ok(tasks)
}

// ── projects ─────────────────────────────────────────────────────────────────

/// A project, as the Todoist page and the popup list it.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Project {
    id: String,
    name: String,
    /// Todoist's name for the colour, `berry_red` to `taupe`; the shell maps
    /// it to one of its own.
    color: String,
    /// The account's Inbox, where Quick Add puts a task that names no
    /// project.
    inbox: bool,
}

/// What `projects` prints, with `stale`, `cached_at`, `offline` and
/// `synced_at` as `Status` has them.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Projects {
    configured: bool,
    projects: Vec<Project>,
    error: String,
    stale: bool,
    cached_at: String,
    offline: bool,
    synced_at: String,
}

/// The account's projects, in Todoist's order, kept as `status` keeps its
/// tasks: the page's choice of a default project and the popup's list of
/// projects are still there to choose from offline, from the view's last
/// answer or the copy `sync` keeps, the newer of the two.
fn cmd_projects(clock: Clock) -> ExitCode {
    print_listing(
        clock,
        "projects.json",
        |api, tok| {
            let data = api.get("/projects", tok, &[("limit", PAGE)])?;
            Ok(Projects {
                projects: projects_of(task_array(&data, &["results"])),
                ..Projects::default()
            })
        },
        |copy| Projects {
            projects: projects_of(&copy.listed(&copy.projects)),
            ..Projects::default()
        },
    )
}

fn projects_of(raw: &[Value]) -> Vec<Project> {
    raw.iter()
        .filter(|p| p.is_object())
        .map(|p| Project {
            id: text_of(p.get("id")),
            name: text_of(p.get("name")),
            color: text_of(p.get("color")),
            // `inbox_project` in v1; `is_inbox_project` was v2's name for it.
            inbox: [p.get("inbox_project"), p.get("is_inbox_project")]
                .contains(&Some(&Value::Bool(true))),
        })
        .collect()
}

/// One project's tasks, every one still open in it, dated or not.
///
/// An id is held to what `task_id_ok` takes, as a task's is, before anything
/// is sent: it names the file the answer is kept in.
fn cmd_project(project_id: Option<&str>, clock: Clock) -> ExitCode {
    let project_id = project_id.unwrap_or("").trim().to_string();
    if !task_id_ok(&project_id) {
        return emit::json(&Status {
            configured: token().is_some(),
            error: if project_id.is_empty() { "no project" } else { "not a project id" }
                .to_string(),
            ..Status::default()
        });
    }
    let offline = |tasks: Vec<Task>| -> Vec<Task> {
        tasks.into_iter().filter(|t| t.project_id == project_id).collect()
    };
    print_view(
        MAX_LISTED,
        by_day,
        clock,
        &format!("project-{project_id}.json"),
        |api, tok| {
            fetch_project_with(&project_id, clock.offset, |path, params| api.get(path, tok, params))
        },
        Some(&offline),
    )
}

fn fetch_project_with(
    project_id: &str,
    offset: UtcOffset,
    get: impl FnOnce(&str, &[(&str, &str)]) -> Result<Value, ReqError>,
) -> Result<Vec<Task>, ReqError> {
    let data = get("/tasks", &[("project_id", project_id), ("limit", PAGE)])?;
    Ok(normalise(task_array(&data, &["results"]), offset))
}

// ── the last good answer ─────────────────────────────────────────────────────

/// The cache directory's name, under `$XDG_CACHE_HOME` or `~/.cache`.
const CACHE_NAME: &str = "jayos-todoist";

/// Where the last good answers are kept: `$XDG_CACHE_HOME/jayos-todoist`,
/// or `~/.cache/jayos-todoist` where that is unset, empty or relative, which
/// the XDG base directory specification says is to be ignored.
///
/// A cache and not state: deleted, the next answer makes it again, and all
/// that is lost is what would have been shown offline in between.
fn cache_dir() -> PathBuf {
    cache_dir_from(env::var_os("XDG_CACHE_HOME"), &paths::home())
}

fn cache_dir_from(xdg: Option<std::ffi::OsString>, home: &Path) -> PathBuf {
    match xdg {
        Some(dir) if Path::new(&dir).is_absolute() => PathBuf::from(dir).join(CACHE_NAME),
        _ => home.join(".cache").join(CACHE_NAME),
    }
}

/// The cache directory, where it is this account's own: a directory, not a
/// link, owned by this account, and closed to every other one, which is
/// made so where it is not. Made 0700 first where `make` is set and it is
/// missing. `None`, said on stderr, where it cannot be had: nothing is then
/// kept or served, and the answer is printed as it would have been.
///
/// The tasks' titles are what is kept, and they are as private as the
/// account: a directory another account could read, or one a link points
/// somewhere else, is not where they go.
fn private_dir(make: bool) -> Option<PathBuf> {
    owned_dir(make, true)
}

/// `private_dir`, saying on stderr why the directory is not used only
/// where `say` is set: a run reads the directory more than once, the copy
/// and the queue before the view's answer, and says so once.
fn owned_dir(make: bool, say: bool) -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let dir = cache_dir();
    if make {
        let _ = fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
    }
    let meta = fs::symlink_metadata(&dir).ok()?;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let euid = unsafe { libc::geteuid() };
    if !meta.is_dir() || meta.uid() != euid {
        if !say {
            return None;
        }
        eprintln!(
            "jayos-todoist: {} is not a directory of this account's, so nothing is kept there",
            dir.display()
        );
        return None;
    }
    if meta.mode() & 0o077 != 0
        && fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).is_err()
    {
        if !say {
            return None;
        }
        eprintln!(
            "jayos-todoist: {} is open to other accounts, so nothing is kept there",
            dir.display()
        );
        return None;
    }
    Some(dir)
}

/// Keep `answer` under `name` as the last good one, with `cached_at` set to
/// `read_at`: 0600, and written beside the file and renamed over it, so that
/// a reader finds the last answer or this one and never half of one. A file
/// that cannot be written is said on stderr and changes nothing else: the
/// answer is printed all the same.
///
/// What is kept is what was printed, cut to the view's length: an answer
/// served from here is that one, counts and all, as it was read, and its
/// marker is what says how old it is.
fn keep(name: &str, answer: &impl Serialize, read_at: OffsetDateTime) {
    let Some(dir) = private_dir(true) else {
        return;
    };
    let Ok(mut value) = serde_json::to_value(answer) else {
        return;
    };
    if let Some(object) = value.as_object_mut() {
        object.insert("cached_at".to_string(), Value::String(rfc3339(read_at)));
    }
    let path = dir.join(name);
    if let Err(e) = write_private(&path, &value.to_string()) {
        eprintln!("jayos-todoist: could not keep the answer in {}: {e}", path.display());
    }
}

/// How long an answer kept for one task's comments, or for one filter, is
/// kept after it was last read from Todoist.
const KEPT_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Take away the kept answers nothing has read in `KEPT_FOR`. Each task whose
/// comments are opened and each filter typed leaves a file, and none was ever
/// taken away. Only those two: the other views are as many as the account's
/// projects, and the copy and the queue are in the same directory. An error
/// leaves the file for the next sync.
fn prune_answers(dir: &Path, now: SystemTime) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with("comments-") || name.starts_with("filter-"))
            || !name.ends_with(".json")
        {
            continue;
        }
        let age = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok());
        if age.is_some_and(|age| age > KEPT_FOR) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Write `text` to `path`, in the cache directory, 0600: beside it first and
/// renamed over it, so that a reader finds the old file or the new one and
/// never half of one.
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    write_file(path, text, false)
}

/// `write_private`, and where `durable` is set the file flushed to the disk
/// before it is renamed into place: `write_durable` says why.
fn write_file(path: &Path, text: &str, durable: bool) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let beside = path.with_file_name(format!(".{name}.{}", std::process::id()));
    let written = (|| -> io::Result<()> {
        // A file left at this name by an earlier run of the same pid is ours.
        let _ = fs::remove_file(&beside);
        let mut file =
            fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&beside)?;
        file.write_all(text.as_bytes())?;
        if durable {
            file.sync_all()?;
        }
        fs::rename(&beside, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&beside);
    }
    written
}

/// The last good answer under `name`, where `error` lets it stand and there
/// is one to read, with the moment it was read, in seconds since 1970, from
/// its `cached_at`: 0 where that does not read, which any copy is newer
/// than.
fn served<T: DeserializeOwned>(name: &str, error: &ReqError) -> Option<(T, i64)> {
    if !passing(error) {
        return None;
    }
    let text = fs::read_to_string(private_dir(false)?.join(name)).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let at = unix_of(&text_of(value.get("cached_at"))).unwrap_or(0);
    Some((serde_json::from_value(value).ok()?, at))
}

/// The seconds since 1970 of a moment as `rfc3339` writes it,
/// `2026-12-04T09:30:00+10:00`: the one shape this program writes and
/// reads back, so nothing more is read. `None` for anything else.
fn unix_of(text: &str) -> Option<i64> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() != 25 || !matches!(chars.get(19), Some('+' | '-')) || chars.get(22) != Some(&':')
    {
        return None;
    }
    let date = parse_due_date(text)?;
    let clock = parse_clock(text)?;
    let field = |at: usize| -> Option<i8> {
        let digits: String = chars.get(at..at + 2)?.iter().collect();
        digits.bytes().all(|b| b.is_ascii_digit()).then(|| digits.parse().ok()).flatten()
    };
    let sign = if chars[19] == '-' { -1 } else { 1 };
    let offset = UtcOffset::from_hms(sign * field(20)?, sign * field(23)?, 0).ok()?;
    Some(PrimitiveDateTime::new(date, clock).assume_offset(offset).unix_timestamp())
}

/// Whether a failure leaves the last good answer standing: Todoist not
/// reached, an answer that did not arrive whole or was not JSON -- a captive
/// portal's page among them -- too many requests, or a fault on Todoist's
/// side. Each says nothing of the tasks.
///
/// A refused token is said as it is, with nothing served over it: the
/// person has to act, and a copy of the list would hide that. So is any
/// other refusal of the request itself, a project that is gone among them,
/// whose tasks are not to be shown as if it were there.
fn passing(error: &ReqError) -> bool {
    match error {
        ReqError::Unreachable(_) | ReqError::BadBody(_) => true,
        ReqError::Http(code) => *code == 429 || *code >= 500,
    }
}

/// A moment as RFC 3339, to the second and with its offset, which is what
/// `cached_at` says and what JavaScript's `Date` reads.
fn rfc3339(at: OffsetDateTime) -> String {
    let (hours, minutes, _) = at.offset().as_hms();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}{:02}:{:02}",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute(),
        at.second(),
        if at.offset().is_negative() { '-' } else { '+' },
        hours.unsigned_abs(),
        minutes.unsigned_abs()
    )
}

// ── due soon ─────────────────────────────────────────────────────────────────

/// The longest lead `due-soon` takes, a day: what it asks Todoist for is
/// today and tomorrow, and no further.
const MAX_LEAD: i64 = 24 * 60;

/// The record of what `due-soon` has named, in the cache directory.
const REMINDED: &str = "reminded.json";

/// A task `due-soon` has named, and the time it named it for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Reminded {
    id: String,
    due: String,
    /// The moment it is due, in seconds since 1970, by which the record is
    /// dropped a day after.
    at: i64,
}

/// The tasks due at a time in the next `minutes`, each named once.
///
/// For the shell's reminders, which run this once a minute while they are
/// on and raise a notification for each task it names. A task is named once
/// for each time it is due: `reminded.json` records its id and `due`, so the
/// next minute's run leaves it out, and a task moved to another time is
/// named again, for that one. A task due on a day and not at a time is never
/// named, having no moment to be ahead of.
///
/// Nothing kept is served, unlike the views: a reminder from an old answer
/// could be of a task already done, so a failure names nothing, and says
/// why in `error`. Where the record cannot be kept, nothing is named and
/// `error` is `"no record"`, since naming the tasks without it would name
/// them again every minute until they were due.
fn cmd_due_soon(minutes: i64, clock: Clock) -> ExitCode {
    let minutes = minutes.clamp(1, MAX_LEAD);
    let Some(tok) = token() else {
        return emit::json(&Status::default());
    };
    let api = Api::new();
    // A task closed or moved while Todoist could not be reached is not one
    // to be reminded of: the queued changes are made to what Todoist says.
    let here = Local::read();
    let marked = Status {
        configured: true,
        synced_at: here.synced_at(),
        queued: here.queue.len(),
        ..Status::default()
    };
    let failed = |error: String| Status { error, ..marked.clone() };
    match fetch_due_with(clock.offset, |path, params| api.get(path, &tok, params)) {
        Err(error) => emit::json(&failed(status_error(&error))),
        Ok(tasks) => {
            let soon = due_within(here.applied(tasks, clock.offset), clock, minutes);
            match remind_once(soon, clock.now) {
                Some(named) => {
                    emit::json(&Status { count: named.len(), tasks: named, ..marked.clone() })
                }
                None => emit::json(&failed("no record".to_string())),
            }
        }
    }
}

/// The one request `due-soon` makes, through `get`, so that a test can read
/// it: today's and tomorrow's tasks, which hold every moment a day's lead
/// can reach.
fn fetch_due_with(
    offset: UtcOffset,
    get: impl FnOnce(&str, &[(&str, &str)]) -> Result<Value, ReqError>,
) -> Result<Vec<Task>, ReqError> {
    let data =
        get("/tasks/filter", &[("query", "today | tomorrow"), ("lang", "en"), ("limit", PAGE)])?;
    Ok(normalise(task_array(&data, &["results", "items"]), offset))
}

/// The moment a task is due, from the day and time it falls on by this
/// machine's clock: `None` for one due on a day, or with no date.
fn moment(task: &Task, offset: UtcOffset) -> Option<OffsetDateTime> {
    let day = parse_due_date(&task.day)?;
    let (hours, minutes) = task.time.split_once(':')?;
    let time = Time::from_hms(hours.parse().ok()?, minutes.parse().ok()?, 0).ok()?;
    Some(PrimitiveDateTime::new(day, time).assume_offset(offset))
}

/// The tasks due from now to `minutes` from now, both ends kept, the
/// earliest first and the most urgent first of those due together.
fn due_within(tasks: Vec<Task>, clock: Clock, minutes: i64) -> Vec<(i64, Task)> {
    let end = clock.now + time::Duration::minutes(minutes);
    let mut soon: Vec<(i64, Task)> = tasks
        .into_iter()
        .filter_map(|task| {
            let at = moment(&task, clock.offset)?;
            (at >= clock.now && at <= end).then(|| (at.unix_timestamp(), task))
        })
        .collect();
    soon.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.priority.cmp(&a.1.priority)));
    soon
}

/// Of `soon`, the tasks not yet named for their time, now recorded as
/// named. A record more than a day past its moment is dropped, which keeps
/// the file to the tasks still near. `None` where the record cannot be read
/// or kept; one that does not parse is begun again, at the cost of naming a
/// task twice.
fn remind_once(soon: Vec<(i64, Task)>, now: OffsetDateTime) -> Option<Vec<Task>> {
    let path = private_dir(true)?.join(REMINDED);
    let mut record: Vec<Reminded> = match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            eprintln!("jayos-todoist: could not read {}: {e}", path.display());
            return None;
        }
    };
    let held = record.len();
    let horizon = now.unix_timestamp() - 24 * 60 * 60;
    record.retain(|r| r.at >= horizon);
    let mut named = Vec::new();
    for (at, task) in soon {
        if record.iter().any(|r| r.id == task.id && r.due == task.due) {
            continue;
        }
        record.push(Reminded { id: task.id.clone(), due: task.due.clone(), at });
        named.push(task);
    }
    if record.len() != held || !named.is_empty() {
        let text = serde_json::to_string(&record).ok()?;
        if let Err(e) = write_private(&path, &text) {
            eprintln!("jayos-todoist: could not keep {}: {e}", path.display());
            return None;
        }
    }
    Some(named)
}

// ── search ───────────────────────────────────────────────────────────────────

/// Tasks matching a term, as JSON.
///
/// Uses Todoist's own `search:` filter rather than fetching everything and
/// matching here: the server searches content, descriptions and comments, and
/// knows about projects this widget never fetches.
///
/// Unlike `status`, this is not restricted to today -- searching is how you
/// find the thing you scheduled for next month. It is also not sorted: the
/// order Todoist returns is the order the launcher lists.
///
/// Where Todoist refused it or could not be reached it prints what `filter`
/// does, the object with why in `error`, and not an empty list, which the
/// launcher and the popup read as nothing found. Nothing typed and no token are
/// an empty list still: nothing was asked.
fn cmd_search(term: &str, clock: Clock) -> ExitCode {
    let term = term.trim();
    let Some(tok) = token() else {
        return emit::empty_list();
    };
    if term.is_empty() {
        return emit::empty_list();
    }

    let query = format!("search: {term}");
    match Api::new().get("/tasks/filter", &tok, &[("query", &query), ("lang", "en")]) {
        // "results" only, no "items": the Python's default here was a bare
        // list rather than the document, so a response in any other shape is
        // no results.
        Ok(data) => {
            let mut tasks = normalise(task_array(&data, &["results"]), clock.offset);
            tasks.truncate(MAX_TASKS);
            emit::json(&tasks)
        }
        Err(error) => emit::json(&Status {
            configured: true,
            error: status_error(&error),
            ..Status::default()
        }),
    }
}

// ── complete ─────────────────────────────────────────────────────────────────

/// Whether `id` can be a task's id: letters, digits, `_` and `-`, which are
/// what Todoist's ids are made of.
///
/// The id goes into the request's path, so one with a `/`, a `?` or a `..`
/// in it would ask for another path on Todoist than the task's -- with the
/// token -- and is refused before anything is sent.
fn task_id_ok(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn cmd_complete(task_id: Option<&str>, clock: Clock) -> ExitCode {
    let task_id = task_id.unwrap_or("").trim();
    let Some(tok) = token() else {
        return emit::failure("no token configured");
    };
    if task_id.is_empty() {
        return emit::failure("complete needs a task id");
    }
    if !task_id_ok(task_id) {
        return emit::failure("that is not a task id");
    }

    // `item_close`, which does what Todoist's own apps do: a task is
    // completed, and a repeating one moved to its next date. A Sync command
    // and not `POST /tasks/<id>/close`, so that it carries a UUID, and a
    // close sent again -- after an answer that never came, or from the
    // queue -- is not a repeating task moved on by two dates.
    //
    // The failure stays vague on purpose, as it always has: the reason is
    // on stderr, from the request that failed.
    commit(
        &tok,
        vec![Command::new("item_close", serde_json::json!({ "id": task_id }), "complete", task_id)],
        "could not close the task",
        false,
        clock.now,
    )
}

// ── reopen ───────────────────────────────────────────────────────────────────

/// Open a closed task again: what the popup's Undo runs, a few seconds after
/// a close.
///
/// Todoist puts a reopened task back with its subtasks and its section. A
/// repeating task is not closed by a close but moved to its next date, which
/// a reopen does not move back; the popup offers no Undo for one, and the
/// `recurring` key is how it knows.
///
/// `item_uncomplete`, a Sync command with a UUID, as a close is: an Undo
/// queued while Todoist could not be reached goes after the close it undoes.
fn cmd_reopen(task_id: Option<&str>, clock: Clock) -> ExitCode {
    let task_id = task_id.unwrap_or("").trim();
    let Some(tok) = token() else {
        return emit::failure("no token configured");
    };
    if !task_id_ok(task_id) {
        return emit::failure("reopen needs a task id");
    }
    commit(
        &tok,
        vec![Command::new(
            "item_uncomplete",
            serde_json::json!({ "id": task_id }),
            "reopen",
            task_id,
        )],
        "could not reopen the task",
        false,
        clock.now,
    )
}

// ── postpone ─────────────────────────────────────────────────────────────────

/// Move a task to another day: tomorrow, next week, or a date; or to no day,
/// with `none`.
///
/// The task is read first, since how its date is written depends on what it
/// is. A task due on a day is given the new day, and one due at a floating
/// time the new day at the same time. `none` takes the date away, and a
/// task that has none already is told so with nothing sent. Two are
/// refused a new day, with the reason:
///
///   A repeating task's date is its rule. Todoist's reference says that a
///   date set from a date "does not allow you to create recurring due dates",
///   so writing the new day would end the repetition, which is not what
///   postponing means.
///
///   A time fixed to a zone is an instant in UTC, and moving it a day here
///   would be arithmetic in a zone this program does not know.
///
/// Both are left to Todoist, where the person can see what changes. Of the
/// two, only the repeating task is refused `none` as well: its date is its
/// rule, and taking it away would end the repetition, where a time fixed to
/// a zone is taken away with no arithmetic at all.
fn cmd_postpone(task_id: Option<&str>, when: &str, clock: Clock) -> ExitCode {
    let task_id = task_id.unwrap_or("").trim();
    let Some(tok) = token() else {
        return emit::failure("no token configured");
    };
    if !task_id_ok(task_id) {
        return emit::failure("postpone needs a task id");
    }
    let Some(target) = postpone_target(when, clock.today) else {
        return emit::failure(
            "postpone takes tomorrow, next week, none, or a date from today on, YYYY-MM-DD",
        );
    };

    let api = Api::new();
    let path = format!("/tasks/{task_id}");
    let task = match api.get(&path, &tok, &[]) {
        Ok(task) => task,
        Err(error) => {
            return emit::failure(format!("could not read the task: {}", status_error(&error)))
        }
    };
    let body = match target {
        Postponed::To(day) => postpone_body(&task, day),
        Postponed::NoDate => match clear_body(&task) {
            Ok(Some(body)) => Ok(body),
            // Read first all the same, as for a day: whether there is a
            // date to take away is Todoist's to say, and the answer to a
            // task with none is that nothing had to change.
            Ok(None) => return emit::success_with("it has no date"),
            Err(why) => Err(why),
        },
    };
    let body = match body {
        Ok(body) => body,
        Err(why) => return emit::failure(why),
    };
    match api.post(&path, &tok, Some(&body)) {
        Ok(_) => emit::success(),
        Err(error) => {
            emit::failure(format!("could not postpone the task: {}", status_error(&error)))
        }
    }
}

/// The day `when` names, counted from `today`: `tomorrow`; `next week`, the
/// Monday after today, as Todoist's own scheduler means it; or a date,
/// `YYYY-MM-DD`, today or later. `None` for anything else, a day already gone
/// among it.
fn postpone_date(when: &str, today: Date) -> Option<Date> {
    let when = when.trim().to_lowercase();
    let when = when.split_whitespace().collect::<Vec<_>>().join(" ");
    match when.as_str() {
        "tomorrow" => today.next_day(),
        "next week" => {
            let days = 7 - i64::from(today.weekday().number_days_from_monday());
            today.checked_add(time::Duration::days(days))
        }
        date if date.chars().count() == 10 => parse_due_date(date).filter(|day| *day >= today),
        _ => None,
    }
}

/// What `postpone` is asked to give a task: a day, or no date at all.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Postponed {
    To(Date),
    NoDate,
}

/// What `when` asks of `postpone`: `none`, in any case, for no date, or the
/// day `postpone_date` reads. Only the one word clears a date, so that a
/// slip of the keyboard is refused rather than read as a date taken away,
/// and `subtask`'s `--due`, which reads `postpone_date`, never takes it: a
/// subtask with no `--due` already has no date.
fn postpone_target(when: &str, today: Date) -> Option<Postponed> {
    if when.trim().eq_ignore_ascii_case("none") {
        return Some(Postponed::NoDate);
    }
    postpone_date(when, today).map(Postponed::To)
}

/// Why a repeating task is refused by `postpone`, a day or `none` alike.
const REPEATING: &str = "a repeating task's date is its rule, so it is postponed in Todoist";

/// The body that gives `task` the day `target`, or why it will not be given
/// one here.
fn postpone_body(task: &Value, target: Date) -> Result<Value, &'static str> {
    let due = match task.get("due") {
        Some(due @ Value::Object(_)) => due,
        // A task with no date is given the day.
        _ => return Ok(serde_json::json!({ "due_date": date_text(target) })),
    };
    if due.get("is_recurring") == Some(&Value::Bool(true)) {
        return Err(REPEATING);
    }
    let date = text_of(due.get("date"));
    if date.ends_with('Z') {
        return Err("a task fixed to a time zone is postponed in Todoist");
    }
    match parse_clock(&date) {
        // The day at the same floating time, written as Todoist itself
        // writes one in `due.string`, and read in English whatever language
        // the account's dates are.
        Some(clock) => Ok(serde_json::json!({
            "due_string": format!("{} {}", date_text(target), hh_mm(clock)),
            "due_lang": "en",
        })),
        None => Ok(serde_json::json!({ "due_date": date_text(target) })),
    }
}

/// The body that takes `task`'s date away: `None` where it has none to
/// take, and why not where it repeats.
///
/// `no date` as a `due_string`, read in English, is what Todoist's own date
/// field takes to remove a date (its help, *Introduction to dates and
/// time*), and an update's `due_string` is read as words typed there are.
/// The API reference says no more of removing one than that a due field
/// left out is kept, which is why no shorter body takes it away.
fn clear_body(task: &Value) -> Result<Option<Value>, &'static str> {
    let due = match task.get("due") {
        Some(due @ Value::Object(_)) => due,
        _ => return Ok(None),
    };
    if due.get("is_recurring") == Some(&Value::Bool(true)) {
        return Err(REPEATING);
    }
    Ok(Some(serde_json::json!({ "due_string": "no date", "due_lang": "en" })))
}

// ── priority ─────────────────────────────────────────────────────────────────

/// Set a task's priority: `1` to `4`, or `p1` to `p4`, p1 the highest, as
/// Todoist's own apps name them. What the matrix runs to move a task from
/// one quadrant to another.
///
/// One `item_update` and no read first, unlike `postpone`: a priority is a
/// field of its own, and an update that names it alone leaves the task's
/// date, and a repeating task's rule, as they were, so no task has to be
/// told apart. The level is refused before anything is sent, as an id is.
/// A Sync command, queued where Todoist cannot be reached, as `commit` says.
fn cmd_priority(task_id: Option<&str>, level: &str, clock: Clock) -> ExitCode {
    let task_id = task_id.unwrap_or("").trim();
    let Some(tok) = token() else {
        return emit::failure("no token configured");
    };
    if !task_id_ok(task_id) {
        return emit::failure("priority needs a task id");
    }
    let Some(level) = priority_level(level) else {
        return emit::failure("priority takes 1, 2, 3 or 4, or p1 to p4, p1 the highest");
    };
    commit(
        &tok,
        vec![Command::new(
            "item_update",
            update_args(task_id, priority_body(level)),
            "priority",
            task_id,
        )],
        "could not set the task's priority",
        true,
        clock.now,
    )
}

/// The level `text` names, 1 the highest to 4: a digit, or the same with a
/// `p` before it, in either case, as Todoist writes `p1` and a person may
/// type `P1`. `None` for anything else, a `p0` or a `5` among it, which
/// Todoist has no level for.
fn priority_level(text: &str) -> Option<i64> {
    let text = text.trim().to_ascii_lowercase();
    let digit = text.strip_prefix('p').unwrap_or(&text);
    match digit {
        "1" | "2" | "3" | "4" => digit.parse().ok(),
        _ => None,
    }
}

/// The update that gives a task `level`, in the API's scale, and nothing
/// else.
fn priority_body(level: i64) -> Value {
    serde_json::json!({ "priority": api_priority(level) })
}

// ── subtask ──────────────────────────────────────────────────────────────────

/// What `subtask` was given: the parent's id, its text, and `--due`'s words
/// where it was given.
#[derive(Debug, Default, PartialEq)]
struct Subtask {
    parent: String,
    text: String,
    due: Option<String>,
}

/// The words after a verb, in the order they were typed: argv with the verb
/// taken out, the first word that is not a flag, as `Args` takes it.
fn after_the_verb(mut argv: Vec<String>) -> Vec<String> {
    if let Some(at) = argv.iter().position(|word| !word.starts_with("--")) {
        argv.remove(at);
    }
    argv
}

/// `subtask`'s words, read in their order, which `Args` does not keep: it
/// puts a flag's words with the positionals, and `--due next week Write the
/// intro` would leave no way to tell the date's words from the text's.
///
/// `--due` takes the word after it, or two where they are `next week`, the
/// one value of postpone's that is two words; `--due=<when>` takes what
/// follows the `=`. Either may stand anywhere after the verb. A `--due` with
/// no word after it, or given twice, is a `when` of no words, which no date
/// reads, so the verb is refused rather than given a date nobody chose. The
/// first other word is the parent's id, and the rest are the text, joined by
/// a space, as `postpone`'s are. Another `--` word is dropped, as `Args`
/// drops a flag no verb reads.
fn subtask_args(words: &[String]) -> Subtask {
    let mut rest: Vec<&str> = Vec::new();
    let mut due: Option<String> = None;
    let mut words = words.iter().peekable();
    while let Some(word) = words.next() {
        let when = if word == "--due" {
            match words.next() {
                Some(first)
                    if first.eq_ignore_ascii_case("next")
                        && words.peek().is_some_and(|w| w.eq_ignore_ascii_case("week")) =>
                {
                    let week = words.next().map(String::as_str).unwrap_or_default();
                    format!("{first} {week}")
                }
                Some(first) => first.clone(),
                None => String::new(),
            }
        } else if let Some(value) = word.strip_prefix("--due=") {
            value.to_string()
        } else {
            if !word.starts_with("--") {
                rest.push(word);
            }
            continue;
        };
        due = Some(if due.is_some() { String::new() } else { when });
    }
    Subtask {
        parent: rest.first().map(|id| id.trim().to_string()).unwrap_or_default(),
        text: rest.get(1..).unwrap_or(&[]).join(" ").trim().to_string(),
        due,
    }
}

/// Why `subtask` refuses a `--due`: the words it takes, `none` not among
/// them.
const SUBTASK_DUE: &str =
    "subtask's --due takes today, tomorrow, next week, or a date from today on, YYYY-MM-DD";

/// The day `--due` names: `today`, or what `postpone` takes but `none`,
/// which `postpone_date` does not read.
fn subtask_date(when: &str, today: Date) -> Option<Date> {
    if when.trim().eq_ignore_ascii_case("today") {
        return Some(today);
    }
    postpone_date(when, today)
}

/// The task that makes `text` a subtask of `parent`, on `due` where it has
/// a day. No project: Todoist puts a subtask in its parent's.
fn subtask_body(parent: &str, text: &str, due: Option<Date>) -> Value {
    let mut body = serde_json::json!({ "content": text, "parent_id": parent });
    if let Some(day) = due {
        body["due_date"] = Value::String(date_text(day));
    }
    body
}

/// Add one task under another: what the review runs for each step of a task
/// it splits, each on a day of its own or on none.
///
/// /tasks, not /tasks/quick as `add` uses: a step's words are written as
/// typed, since Quick Add would read `p1`, `#Name`, `@label` or a date in
/// them as fields and take them out of the text. The day is `--due`'s, and
/// nothing else of the task is set.
///
/// The reply names the task made, so that a split can be undone by deleting
/// what it made. Where Todoist's answer names no id this program could
/// send back, the task is still made, and `ok` is still true with a message
/// that says so, as `add` says a task it could not move: a caller that took
/// a failure for no task and added again would make two.
fn cmd_subtask(given: &Subtask, clock: Clock) -> ExitCode {
    let Some(tok) = token() else {
        return emit::failure("no token configured");
    };
    if !task_id_ok(&given.parent) {
        return emit::failure("subtask needs a task id");
    }
    if given.text.is_empty() {
        return emit::failure("subtask needs some text");
    }
    let due = match given.due.as_deref().map(|when| subtask_date(when, clock.today)) {
        None => None,
        Some(Some(day)) => Some(day),
        Some(None) => return emit::failure(SUBTASK_DUE),
    };
    let api = Api::new();
    let body = subtask_body(&given.parent, &given.text, due);
    let made = add_subtask_with(&body, |path, body| {
        let mut response = api.post(path, &tok, Some(body))?;
        // The task is made once the status says so, and a body that does
        // not read is an answer naming no task, not a failure.
        Ok(read_json(&mut response).unwrap_or(Value::Null))
    });
    match made {
        Ok(Some(id)) => emit::success_with_id(id),
        Ok(None) => emit::success_with("added: Todoist did not say which task"),
        Err(error) => emit::failure(format!("could not add the subtask: {}", status_error(&error))),
    }
}

/// The one request a subtask makes, through `post`, which hands back the
/// answer read; and the id of the task it made, where the answer names one
/// `task_id_ok` takes, since that id is what `delete` will be given.
fn add_subtask_with(
    body: &Value,
    post: impl FnOnce(&str, &Value) -> Result<Value, ReqError>,
) -> Result<Option<String>, ReqError> {
    let answer = post("/tasks", body)?;
    let id = text_of(answer.get("id"));
    Ok(task_id_ok(&id).then_some(id))
}

// ── delete ───────────────────────────────────────────────────────────────────

/// Delete a task, for good: what the review runs to take away a duplicate.
///
/// Todoist deletes a task's subtasks with it (its reference's *Delete
/// Task*), and nothing undoes a delete, unlike a close, which `reopen`
/// undoes. So nothing is asked here and nothing is kept: the shell holds a
/// removal for a while before it runs this, and that while is the undo.
fn cmd_delete(task_id: Option<&str>, clock: Clock) -> ExitCode {
    let task_id = task_id.unwrap_or("").trim();
    let Some(tok) = token() else {
        return emit::failure("no token configured");
    };
    if !task_id_ok(task_id) {
        return emit::failure("delete needs a task id");
    }
    // `item_delete`, with a UUID, queued where Todoist cannot be reached:
    // a delete queued behind a close of the same task finds it closed, and
    // Todoist deletes it all the same.
    commit(
        &tok,
        vec![Command::new("item_delete", serde_json::json!({ "id": task_id }), "delete", task_id)],
        "could not delete the task",
        true,
        clock.now,
    )
}

// ── add ──────────────────────────────────────────────────────────────────────

/// The words that mean the text already carries a date.
///
/// Substrings, not words, which is how the Python matched: "exam" contains
/// "am", and "9/3" contains "/". A false positive here only means the task
/// keeps whatever date Todoist's own parser finds, which for "exam" is none --
/// the failure it prevents is the other direction, where "call Sam tomorrow"
/// gets " today" appended and the server is handed two dates to choose between.
const DATE_HINTS: [&str; 28] = [
    "today",
    "tomorrow",
    "tonight",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "next ",
    "in ",
    "at ",
    "am",
    "pm",
    "/",
    "jan",
    "feb",
    "mar",
    "apr",
    "may",
    "jun",
    "jul",
    "aug",
    "sep",
    "oct",
    "nov",
    "dec",
];

/// A bare task with no date hint gets " today" appended, so it lands in the
/// view this widget shows rather than in an undated pile the badge never
/// counts.
fn with_date_hint(content: &str) -> String {
    let lowered = content.to_lowercase();
    if DATE_HINTS.iter().any(|hint| lowered.contains(hint)) {
        content.to_string()
    } else {
        format!("{content} today")
    }
}

/// Create a task through Todoist's own Quick Add parser.
///
/// /tasks/quick, not /tasks: the server parses "p1", "#Project", "@label" and
/// natural-language dates exactly as typing into Todoist would. Building a task
/// object here instead would mean reimplementing that parser and getting it
/// subtly wrong -- and it is the reason quick add is worth having at all.
///
/// `--project=<id>` is the shell's default project. Quick Add takes no
/// project but the one the text names, so a task whose text names none is
/// added, then moved there. A move that fails leaves the task added, in the
/// Inbox, and says so with `ok` still true: the add happened, and a caller
/// that took a failure for no task and added again would make two.
fn cmd_add(text: &str, project: Option<&str>) -> ExitCode {
    let text = text.trim();
    let Some(tok) = token() else {
        return emit::failure("no token configured");
    };
    if text.is_empty() {
        return emit::failure("add needs some text");
    }

    let content = with_date_hint(text);
    let body = serde_json::json!({ "text": content });
    let api = Api::new();
    let mut response = match api.post("/tasks/quick", &tok, Some(&body)) {
        Ok(response) => response,
        // status_error's vocabulary, which names the problem without naming
        // the credential.
        Err(error) => {
            return emit::failure(format!("could not add the task: {}", status_error(&error)))
        }
    };
    let project = project.map(str::trim).filter(|p| !p.is_empty());
    let Some(project) = project.filter(|_| !names_a_project(text)) else {
        // No reading of the response: the Python sent this to v1 and looked
        // only at whether the request threw.
        return emit::success();
    };

    let added = read_json(&mut response).unwrap_or(Value::Null);
    let id = text_of(added.get("id"));
    if !task_id_ok(&id) {
        return emit::success_with("added to the Inbox: Todoist did not say which task to move");
    }
    if text_of(added.get("project_id")) == project {
        return emit::success();
    }
    let to = serde_json::json!({ "project_id": project });
    match api.post(&format!("/tasks/{id}/move"), &tok, Some(&to)) {
        Ok(_) => emit::success(),
        Err(_) => {
            emit::success_with("added to the Inbox: it could not be moved to the default project")
        }
    }
}

/// Whether the text names a project the way Quick Add reads one, `#Name`:
/// a word that starts with `#` and has more after it.
fn names_a_project(text: &str) -> bool {
    text.split_whitespace().any(|word| word.len() > 1 && word.starts_with('#'))
}

// ── the copy on this machine ─────────────────────────────────────────────────

/// The copy of the account `sync` keeps, in the cache directory.
const SYNCED: &str = "sync.json";

/// The changes kept on this machine, waiting to be sent, in the order made.
const QUEUE: &str = "queue.json";

/// The changes Todoist refused when they were sent from the queue, kept
/// until `sync` has said them.
const DROPPED: &str = "dropped.json";

/// The lock every change and every sync takes, so that two runs at once
/// cannot each read the queue, add to it and write it back, one of the two
/// additions lost.
const LOCK: &str = "queue.lock";

/// What `sync` asks Todoist for: the tasks and what a task names, and
/// nothing of the account's settings, collaborators or notifications.
const RESOURCES: &str = r#"["items","projects","sections","labels","notes"]"#;

/// The most changes kept waiting. A day offline is not a thousand changes,
/// and a queue past this is something wrong, not a person working.
const MAX_QUEUE: usize = 1000;

/// The most commands one request carries: Todoist's reference's *Maximum
/// Sync Commands* is 100.
const BATCH: usize = 100;

/// The most bytes of commands one request carries, half the 1 MiB its
/// reference's *Payload Size* allows a POST, so that a batch of long
/// comments is never refused whole for its size.
const BATCH_BYTES: usize = 512 * 1024;

/// The most a comment holds, in characters: Todoist's own limit for one,
/// from its reference's *Create Comment*.
const MAX_COMMENT: usize = 15000;

/// The most `edit` or `comment` reads from stdin, in bytes: a comment at
/// Todoist's limit, every character four bytes, with room to spare.
const MAX_STDIN: u64 = 64 * 1024;

/// The copy of the account `sync` keeps: each resource by id, as Todoist
/// sent it, and the token that asks for what changed since.
///
/// Each object is kept whole, as sent, rather than cut to what a task
/// prints, so that a key added to a task later is read from the copy as it
/// is from an answer, with no sync to make it again.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Synced {
    sync_token: String,
    synced_at: String,
    synced_unix: i64,
    items: BTreeMap<String, Value>,
    projects: BTreeMap<String, Value>,
    sections: BTreeMap<String, Value>,
    labels: BTreeMap<String, Value>,
    notes: BTreeMap<String, Value>,
}

impl Synced {
    /// Every open task the copy holds, as an answer's would be read.
    fn tasks(&self, offset: UtcOffset) -> Vec<Task> {
        normalise(&self.items.values().cloned().collect::<Vec<_>>(), offset)
    }

    /// The objects of one resource in Todoist's order: by `order_key`, the
    /// order its reference says each sorts by, then by the older orders a
    /// resource not yet moved to keys has, then by name.
    fn listed(&self, of: &BTreeMap<String, Value>) -> Vec<Value> {
        let mut listed: Vec<Value> = of.values().cloned().collect();
        let order = |v: &Value| -> (String, i64, String) {
            let number = ["child_order", "item_order", "section_order"]
                .iter()
                .find_map(|key| v.get(*key).and_then(Value::as_i64))
                .unwrap_or(0);
            (text_of(v.get("order_key")), number, text_of(v.get("name")))
        };
        listed.sort_by_key(order);
        listed
    }
}

/// Whether an object a sync sent is one to take out of the copy: deleted;
/// a task completed; a project or a section archived. A full sync sends
/// none of these, and an incremental one sends each to say it is gone.
fn gone(resource: &str, object: &Value) -> bool {
    let flag = |key: &str| object.get(key) == Some(&Value::Bool(true));
    flag("is_deleted")
        || (resource == "items" && flag("checked"))
        || (matches!(resource, "projects" | "sections") && flag("is_archived"))
}

/// Make the copy what a sync's answer says: everything it sent put in, by
/// id, over what was there, and everything it says is gone taken out; all
/// of it replaced where the answer is a full sync. The answer's
/// `sync_token` is what the next sync sends, and one without it is not an
/// answer this can go on from, so the copy is left as it was.
fn merge(copy: &mut Synced, answer: &Value, now: OffsetDateTime) -> Result<(), ReqError> {
    let token = text_of(answer.get("sync_token"));
    if token.is_empty() {
        eprintln!("jayos-todoist: the sync's answer named no sync_token");
        return Err(ReqError::BadBody("JSONDecodeError"));
    }
    let full = answer.get("full_sync") == Some(&Value::Bool(true));
    for (resource, held) in [
        ("items", &mut copy.items),
        ("projects", &mut copy.projects),
        ("sections", &mut copy.sections),
        ("labels", &mut copy.labels),
        ("notes", &mut copy.notes),
    ] {
        if full {
            held.clear();
        }
        for object in answer.get(resource).and_then(Value::as_array).into_iter().flatten() {
            let id = text_of(object.get("id"));
            if id.is_empty() {
                continue;
            }
            if gone(resource, object) {
                held.remove(&id);
            } else {
                held.insert(id, object.clone());
            }
        }
    }
    copy.sync_token = token;
    copy.synced_at = rfc3339(now);
    copy.synced_unix = now.unix_timestamp();
    Ok(())
}

/// What this machine holds of the account, read without the lock: the copy
/// and the queue, each written whole and renamed into place, so a read
/// finds the last one or the one before it and never half of one.
#[derive(Debug, Default)]
struct Local {
    copy: Option<Synced>,
    queue: Vec<Command>,
}

impl Local {
    fn read() -> Local {
        let Some(dir) = owned_dir(false, false) else {
            return Local::default();
        };
        let copy = fs::read_to_string(dir.join(SYNCED))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        let queue = fs::read_to_string(dir.join(QUEUE))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Local { copy, queue }
    }

    fn synced_at(&self) -> String {
        self.copy.as_ref().map(|copy| copy.synced_at.clone()).unwrap_or_default()
    }

    /// `tasks` with each one's comments counted from the copy, and the
    /// queued changes made to them in the order they were made: what
    /// Todoist will say once the queue is sent.
    fn applied(&self, mut tasks: Vec<Task>, offset: UtcOffset) -> Vec<Task> {
        if let Some(copy) = &self.copy {
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            for note in copy.notes.values() {
                *counts.entry(text_of(note.get("item_id"))).or_default() += 1;
            }
            for task in &mut tasks {
                task.comment_count = counts.get(&task.id).copied().unwrap_or(0);
            }
        }
        if self.queue.is_empty() {
            return tasks;
        }
        let known = self.copy.as_ref().map(|copy| copy.tasks(offset)).unwrap_or_default();
        overlay(tasks, known, &self.queue, offset)
    }
}

/// `tasks` with the changes `queue` holds made to them, in order.
///
/// What each command does is read from its own arguments, as Todoist would
/// do it, so far as this program can say without Todoist: a close takes a
/// task away with every task under it, but not one that repeats, which
/// Todoist moves to a next date only it can work out; a delete takes the same;
/// a due date given as words is left as it was,
/// since only Todoist's parser reads them. A reopened task is not put back,
/// having no copy here to put back.
///
/// `known` is every task the copy holds. A view is a part of them, and a
/// subtask due today is in one that its parent, with no date, is not. An
/// update is made to it too, so a task that has stopped repeating is closed as
/// one that does not.
fn overlay(
    mut tasks: Vec<Task>,
    mut known: Vec<Task>,
    queue: &[Command],
    offset: UtcOffset,
) -> Vec<Task> {
    for command in queue {
        let args = &command.args;
        let id = text_of(args.get("id"));
        match command.kind.as_str() {
            "item_close" if tasks.iter().chain(&known).any(|t| t.id == id && t.recurring) => {}
            "item_close" | "item_delete" => {
                let taken = with_subtasks(&id, &tasks, &known);
                tasks.retain(|t| !taken.contains(&t.id));
            }
            "item_update" => {
                for task in tasks.iter_mut().chain(&mut known).filter(|t| t.id == id) {
                    apply_update(task, args, offset);
                }
            }
            "item_move" => {
                if let Some(task) = tasks.iter_mut().find(|t| t.id == id) {
                    if let Some(project) = args.get("project_id") {
                        task.project_id = text_of(Some(project));
                        task.section_id.clear();
                    }
                    if let Some(section) = args.get("section_id") {
                        task.section_id = text_of(Some(section));
                    }
                }
            }
            "note_add" => {
                let of = text_of(args.get("item_id"));
                if let Some(task) = tasks.iter_mut().find(|t| t.id == of) {
                    task.comment_count += 1;
                }
            }
            _ => {}
        }
    }
    tasks
}

/// `id` and the id of every task under it, to any depth, in `tasks` and
/// `known`. Each pass adds a level, and one that adds nothing is the last, so
/// tasks that name each other as their parents end it too.
fn with_subtasks(id: &str, tasks: &[Task], known: &[Task]) -> BTreeSet<String> {
    let mut found = BTreeSet::from([id.to_string()]);
    // A task at the top names no parent, and is under nothing.
    found.remove("");
    loop {
        let before = found.len();
        for task in tasks.iter().chain(known) {
            if found.contains(&task.parent_id) {
                found.insert(task.id.clone());
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

/// One `item_update`'s fields made to `task`, those this program can read.
fn apply_update(task: &mut Task, args: &Value, offset: UtcOffset) {
    if let Some(Value::String(content)) = args.get("content") {
        task.content = content.clone();
    }
    if let Some(Value::String(description)) = args.get("description") {
        task.description = description.clone();
    }
    if let Some(priority) = args.get("priority").and_then(Value::as_i64) {
        task.priority = priority;
    }
    if let Some(labels) = args.get("labels").filter(|l| l.is_array()) {
        task.labels = labels_of(Some(labels));
    }
    match args.get("deadline") {
        Some(Value::Null) => task.deadline.clear(),
        Some(deadline) => {
            if let Some(day) = parse_due_date(&text_of(deadline.get("date"))) {
                task.deadline = date_text(day);
            }
        }
        None => {}
    }
    if let Some(duration) = args.get("duration") {
        task.duration = minutes_of(Some(duration));
    }
    match args.get("due") {
        Some(Value::Null) => {
            task.due.clear();
            task.day.clear();
            task.time.clear();
            task.recurring = false;
            task.recurrence.clear();
        }
        Some(due) => {
            // A date is read as Todoist would store it; words are left to
            // Todoist's parser, and the task keeps its date until a sync.
            let date = text_of(due.get("date"));
            if !date.is_empty() {
                (task.day, task.time) = day_and_time(&date, offset);
                task.due = date;
                task.recurring = false;
                task.recurrence.clear();
            }
        }
        None => {}
    }
}

// ── the queue ────────────────────────────────────────────────────────────────

/// One change, as a Sync command: what it does, its arguments, and the
/// UUID Todoist knows it by.
///
/// The UUID is made once, when the change is, and kept with it until
/// Todoist has answered it. Todoist does not run a command a second time
/// that has the UUID of one it ran (its reference's *Command UUID*, for at
/// least fourteen days), so a change sent again -- after an answer lost on
/// the way back, or from the queue after a crash -- is made once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Command {
    uuid: String,
    #[serde(rename = "type")]
    kind: String,
    args: Value,
    /// The id the command gives a thing it makes, until Todoist says the
    /// real one; empty for a command that makes nothing.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    temp_id: String,
    /// The verb that made it, and the task it is of, for a report of a
    /// change Todoist refused.
    #[serde(default)]
    verb: String,
    #[serde(default)]
    task_id: String,
}

impl Command {
    fn new(kind: &str, args: Value, verb: &str, task_id: &str) -> Command {
        Command {
            uuid: new_uuid(),
            kind: kind.to_string(),
            args,
            temp_id: String::new(),
            verb: verb.to_string(),
            task_id: task_id.to_string(),
        }
    }

    /// A command that makes something, which Todoist names by `temp_id`
    /// until it says the real id in its answer's `temp_id_mapping`.
    fn making(kind: &str, args: Value, verb: &str, task_id: &str) -> Command {
        Command { temp_id: new_uuid(), ..Command::new(kind, args, verb, task_id) }
    }

    /// The command as Todoist reads it: its type, UUID and arguments, and
    /// its `temp_id` where it makes something, and nothing of this
    /// program's own.
    fn wire(&self) -> Value {
        let mut wire =
            serde_json::json!({ "type": self.kind, "uuid": self.uuid, "args": self.args });
        if !self.temp_id.is_empty() {
            wire["temp_id"] = Value::String(self.temp_id.clone());
        }
        wire
    }
}

/// An `item_update`'s arguments: the task's id and `fields`.
fn update_args(id: &str, fields: Value) -> Value {
    let mut args = serde_json::json!({ "id": id });
    if let (Some(args), Value::Object(fields)) = (args.as_object_mut(), fields) {
        args.extend(fields);
    }
    args
}

/// A random UUID, version 4, from the kernel's random source.
///
/// Its whole job is to be unlike every other this account's changes carry,
/// since Todoist skips a command whose UUID it has seen. A time and a count
/// stand in where the kernel will not answer, which on Linux 3.17 and later
/// it always does.
fn new_uuid() -> String {
    let mut bytes = [0u8; 16];
    let mut filled = 0;
    while filled < bytes.len() {
        // SAFETY: the pointer and length are of the unfilled end of
        // `bytes`, which getrandom writes at most that many bytes into.
        let got = unsafe {
            libc::getrandom(bytes[filled..].as_mut_ptr().cast(), bytes.len() - filled, 0)
        };
        if got <= 0 {
            break;
        }
        filled += got.unsigned_abs();
    }
    if filled < bytes.len() {
        let nanos = OffsetDateTime::now_utc().unix_timestamp_nanos();
        let seed = nanos ^ (i128::from(std::process::id()) << 64);
        bytes.copy_from_slice(&seed.to_le_bytes());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

/// A change Todoist refused when it was sent from the queue: the server's
/// word stands, and the change is said, not kept to be refused again.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Dropped {
    /// The command's UUID, as it was sent.
    uuid: String,
    /// The verb that made the change: `complete`, `edit`, `comment` and the
    /// rest.
    verb: String,
    task_id: String,
    /// Why, in `refusal`'s words.
    error: String,
    /// When it was refused, RFC 3339 on this machine's clock.
    at: String,
}

/// The queue, held under the lock from the moment it is read until it is
/// written back: one change at a time, and one sync, in the order they
/// came.
struct Queue {
    /// Where it is kept; `None` where it cannot be kept, so that nothing is
    /// queued and a change that cannot be sent says so.
    dir: Option<PathBuf>,
    /// Held while the queue is; let go as it is dropped.
    _lock: Option<fs::File>,
    commands: Vec<Command>,
}

impl Queue {
    /// The queue, locked. Not kept where the cache directory is not this
    /// account's, where the lock cannot be taken, or where the file is
    /// there and cannot be read -- since writing over a queue this could
    /// not read would lose what it holds.
    ///
    /// A file that reads and is not a queue is moved aside, named for the
    /// moment, and said on stderr: kept, for a person to look at, and not
    /// written over.
    fn open(now: OffsetDateTime) -> Queue {
        let none = Queue { dir: None, _lock: None, commands: Vec::new() };
        let Some(dir) = private_dir(true) else {
            return none;
        };
        let Some(lock) = lock(&dir.join(LOCK)) else {
            eprintln!("jayos-todoist: could not lock the queue, so nothing is queued");
            return none;
        };
        let path = dir.join(QUEUE);
        let commands = match fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(commands) => commands,
                Err(e) => {
                    let aside = dir.join(format!("{QUEUE}.unread-{}", now.unix_timestamp()));
                    eprintln!(
                        "jayos-todoist: {} is not a queue ({e}); kept as {}",
                        path.display(),
                        aside.display()
                    );
                    if fs::rename(&path, &aside).is_err() {
                        return none;
                    }
                    Vec::new()
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                eprintln!("jayos-todoist: could not read {}: {e}", path.display());
                return none;
            }
        };
        Queue { dir: Some(dir), _lock: Some(lock), commands }
    }

    /// Write the queue back, durably: whether it was.
    fn save(&self) -> bool {
        let Some(dir) = &self.dir else {
            return false;
        };
        let Ok(text) = serde_json::to_string(&self.commands) else {
            return false;
        };
        let path = dir.join(QUEUE);
        match write_durable(&path, &text) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("jayos-todoist: could not keep {}: {e}", path.display());
                false
            }
        }
    }

    /// Add `refused` to what `sync` will say, the newest hundred kept.
    fn note_dropped(&self, refused: &[(Command, String)], now: OffsetDateTime) {
        let Some(dir) = self.dir.as_ref().filter(|_| !refused.is_empty()) else {
            return;
        };
        let path = dir.join(DROPPED);
        let mut held: Vec<Dropped> = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        for (command, why) in refused {
            eprintln!(
                "jayos-todoist: Todoist refused a queued {} of task {}: {why}",
                command.verb, command.task_id
            );
            held.push(Dropped {
                uuid: command.uuid.clone(),
                verb: command.verb.clone(),
                task_id: command.task_id.clone(),
                error: why.clone(),
                at: rfc3339(now),
            });
        }
        let from = held.len().saturating_sub(100);
        let text = serde_json::to_string(&held[from..]).unwrap_or_default();
        if let Err(e) = write_durable(&path, &text) {
            eprintln!("jayos-todoist: could not keep {}: {e}", path.display());
        }
    }

    /// What `note_dropped` has kept, taken away where `clear` is set.
    fn dropped(&self, clear: bool) -> Vec<Dropped> {
        let Some(dir) = &self.dir else {
            return Vec::new();
        };
        let path = dir.join(DROPPED);
        let held: Vec<Dropped> = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        if clear && !held.is_empty() {
            let _ = fs::remove_file(&path);
        }
        held
    }
}

/// A file locked for this run alone, made 0600 where it is missing, or
/// `None` where it cannot be.
fn lock(path: &Path) -> Option<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
        .ok()?;
    loop {
        // SAFETY: the descriptor is the open file's, which outlives the call.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
            return Some(file);
        }
        if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return None;
        }
    }
}

/// Write `text` to `path` as `write_private` does, and flush it to the disk
/// before it is renamed into place, and the directory after: a queued
/// change is the person's work, and a crash, or the power going, is to find
/// the queue as it was or as it is, never empty.
fn write_durable(path: &Path, text: &str) -> io::Result<()> {
    write_file(path, text, true)?;
    if let Some(dir) = path.parent() {
        fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

/// What became of the commands a queue sent.
#[derive(Debug, Default)]
struct Replayed {
    /// The UUIDs of the commands Todoist answered `ok`.
    done: Vec<String>,
    /// Each `temp_id` Todoist gave a real id.
    made: BTreeMap<String, String>,
    /// The commands it refused, each with why.
    dropped: Vec<(Command, String)>,
    /// Why the commands left in the queue were not answered: `None` where
    /// every one was.
    failure: Option<ReqError>,
}

/// Send `queue`, in order, in batches `send` makes requests of, and take
/// out of it each command Todoist answered, whether it ran it or refused
/// it. What it has not answered is left, in order, for the next time.
///
/// A batch whose request fails with a 400 or another refusal of the request
/// itself was run by no command in it, and will not be if sent again (the
/// reference's *Batching commands*): its commands are dropped, said, as a
/// refusal of each is. A refused token keeps them, since the person can
/// put that right, and so does anything that leaves it unknown whether
/// they ran -- no answer, one cut short, a 429, a fault on Todoist's side,
/// or an answer with no word of a command -- since sending them again with
/// the same UUIDs runs only those that did not.
fn replay(
    queue: &mut Vec<Command>,
    mut send: impl FnMut(&[Value]) -> Result<Value, ReqError>,
) -> Replayed {
    let mut out = Replayed::default();
    while !queue.is_empty() {
        let take = batch_len(queue);
        let wire: Vec<Value> = queue[..take].iter().map(Command::wire).collect();
        let answer = match send(&wire) {
            Ok(answer) => answer,
            Err(ReqError::Http(code))
                if (400..500).contains(&code) && ![401, 403, 429].contains(&code) =>
            {
                for command in queue.drain(..take) {
                    out.dropped.push((command, format!("http {code}")));
                }
                continue;
            }
            Err(error) => {
                out.failure = Some(error);
                break;
            }
        };
        let Some(status) = answer.get("sync_status").and_then(Value::as_object) else {
            eprintln!("jayos-todoist: the answer named no sync_status");
            out.failure = Some(ReqError::BadBody("JSONDecodeError"));
            break;
        };
        if let Some(made) = answer.get("temp_id_mapping").and_then(Value::as_object) {
            for (temp, real) in made {
                out.made.insert(temp.clone(), text_of(Some(real)));
            }
        }
        let mut unanswered = Vec::new();
        for command in queue.drain(..take) {
            match status.get(&command.uuid) {
                Some(Value::String(word)) if word == "ok" => out.done.push(command.uuid),
                Some(refused) => {
                    let why = refusal(refused);
                    out.dropped.push((command, why));
                }
                None => unanswered.push(command),
            }
        }
        if !unanswered.is_empty() {
            eprintln!(
                "jayos-todoist: Todoist's answer said nothing of {} command(s)",
                unanswered.len()
            );
            let rest = std::mem::take(queue);
            *queue = unanswered;
            queue.extend(rest);
            out.failure = Some(ReqError::BadBody("JSONDecodeError"));
            break;
        }
    }
    out
}

/// How many of the queue's first commands one request carries: BATCH at
/// most, and no more than BATCH_BYTES of them, but always one.
fn batch_len(queue: &[Command]) -> usize {
    let mut bytes = 0;
    let mut take = 0;
    for command in queue.iter().take(BATCH) {
        bytes += command.wire().to_string().len();
        if take > 0 && bytes > BATCH_BYTES {
            break;
        }
        take += 1;
    }
    take
}

/// The word for a command Todoist refused, from its error object's
/// `error_tag`, `ITEM_NOT_FOUND`, kept to the characters a tag is made of,
/// or its `error_code` where it has no tag. Todoist's own message is not
/// repeated, since nothing here says what it may carry.
fn refusal(error: &Value) -> String {
    let tag: String = text_of(error.get("error_tag"))
        .chars()
        .filter(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_')
        .take(64)
        .collect();
    if !tag.is_empty() {
        return format!("refused ({tag})");
    }
    match error.get("error_code").and_then(Value::as_i64) {
        Some(code) => format!("refused (error {code})"),
        None => "refused".to_string(),
    }
}

/// Send commands to Todoist's Sync endpoint, and read its answer.
fn send_commands(api: &Api, tok: &Token, batch: &[Value]) -> Result<Value, ReqError> {
    let commands =
        serde_json::to_string(batch).map_err(|_| ReqError::BadBody("JSONDecodeError"))?;
    api.post_form("/sync", tok, &[("commands", &commands)])
}

/// What a change came to.
#[derive(Debug, PartialEq)]
enum Committed {
    /// Todoist made it: the id of what it made, where it made something,
    /// and how many earlier changes, sent before it, it refused.
    Done { made: Option<String>, earlier: usize },
    /// Kept on this machine, to be sent when Todoist can be reached.
    Queued,
    /// Not made, and not kept, with why.
    Refused(String),
}

/// What became of the changes `ours`, the last in `queue`, once the queue
/// is sent through `send`: and the earlier changes Todoist refused.
///
/// `kept` is whether the queue was written to the disk with them in it
/// before anything was sent. A change that could not be sent is queued
/// only where it was, and is otherwise taken out and said as not made; so
/// is one whose token Todoist refused, since queued it would be made later,
/// after an answer that said it was not.
fn settle(
    queue: &mut Vec<Command>,
    ours: &[Command],
    kept: bool,
    send: impl FnMut(&[Value]) -> Result<Value, ReqError>,
) -> (Committed, Vec<(Command, String)>) {
    let uuids: Vec<&str> = ours.iter().map(|c| c.uuid.as_str()).collect();
    let replayed = replay(queue, send);
    let (mine, earlier): (Vec<_>, Vec<_>) =
        replayed.dropped.into_iter().partition(|(c, _)| uuids.contains(&c.uuid.as_str()));
    if let Some((_, why)) = mine.into_iter().next() {
        queue.retain(|c| !uuids.contains(&c.uuid.as_str()));
        // A batch is not one transaction (the reference's *Batching
        // commands*): what ran before the refusal stays made, and is said.
        let made = uuids.iter().filter(|u| replayed.done.iter().any(|d| d == *u)).count();
        let why = if made > 0 {
            format!("{why}, though {made} of its {} changes were made", uuids.len())
        } else {
            why
        };
        return (Committed::Refused(why), earlier);
    }
    if uuids.iter().all(|u| replayed.done.iter().any(|d| d == u)) {
        let made = ours.iter().find_map(|c| replayed.made.get(&c.temp_id)).cloned();
        let made = made.filter(|id| task_id_ok(id));
        return (Committed::Done { made, earlier: earlier.len() }, earlier);
    }
    let failure = replayed.failure.unwrap_or(ReqError::BadBody("JSONDecodeError"));
    if !kept || matches!(failure, ReqError::Http(401 | 403)) {
        queue.retain(|c| !uuids.contains(&c.uuid.as_str()));
        return (Committed::Refused(status_error(&failure)), earlier);
    }
    (Committed::Queued, earlier)
}

/// Make the changes `ours`: queued first, written to the disk, then sent
/// with whatever the queue held before them, in order; and print what
/// became of them, in the envelope.
///
/// Written before it is sent, so that a crash, a kill or the power going
/// while the request is out leaves the change in the queue, with its UUID,
/// and the next sync sends it again -- made once, whether or not the first
/// request reached Todoist. Where Todoist cannot be reached, the answer is
/// `{"ok": true, "queued": true, "message": ...}`, exit 0: the change will
/// be made, and a caller that took it for a failure and made it again
/// would make it twice. `fail` heads the failure's words, with the reason
/// after it where `reason` is set.
fn commit(
    tok: &Token,
    ours: Vec<Command>,
    fail: &str,
    reason: bool,
    now: OffsetDateTime,
) -> ExitCode {
    let mut queue = Queue::open(now);
    if queue.commands.len() + ours.len() > MAX_QUEUE {
        return emit::failure(format!(
            "{fail}: {MAX_QUEUE} changes are waiting to be sent already"
        ));
    }
    queue.commands.extend(ours.iter().cloned());
    let kept = queue.save();
    let api = Api::new();
    let (committed, earlier) =
        settle(&mut queue.commands, &ours, kept, |batch| send_commands(&api, tok, batch));
    if queue.dir.is_some() {
        queue.save();
    }
    queue.note_dropped(&earlier, now);
    match committed {
        Committed::Done { made: Some(id), .. } => emit::success_with_id(id),
        Committed::Done { earlier: 0, .. } => emit::success(),
        Committed::Done { earlier, .. } => emit::success_with(format!(
            "{earlier} change(s) made earlier were refused by Todoist; sync says which"
        )),
        Committed::Queued => emit::success_queued(
            "kept on this machine: Todoist could not be reached, and it is sent with the next sync",
        ),
        Committed::Refused(why) if reason => emit::failure(format!("{fail}: {why}")),
        Committed::Refused(_) => emit::failure(fail),
    }
}

// ── sync ─────────────────────────────────────────────────────────────────────

/// What `sync` prints.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct SyncReply {
    /// Whether the queue was sent, every change in it answered, and the
    /// copy brought up to date.
    ok: bool,
    /// Why not, in `status`'s words, `no token configured`, or `no record`
    /// where the copy could not be kept; empty where `ok`.
    error: String,
    /// Whether Todoist sent the whole account, not what changed since the
    /// last sync.
    full: bool,
    /// When the copy was last brought up to date, RFC 3339, and empty
    /// where it never has been.
    synced_at: String,
    /// How many open tasks the copy holds.
    tasks: usize,
    /// How many queued changes Todoist made this time.
    sent: usize,
    /// How many are still queued.
    queued: usize,
    /// The queued changes Todoist refused, this time and since the last
    /// sync that said them, the oldest first.
    dropped: Vec<Dropped>,
}

/// Send the queue, then bring the copy up to date: the whole account the
/// first time, and after that what changed since the last sync, by the
/// `sync_token` the last one gave.
///
/// What a caller runs when `queued` says changes are waiting, and now and
/// then besides, so that there is a copy to work views out from when
/// Todoist cannot be reached. Exit 0 where `ok`, and 1 where not, with
/// `error` saying why, as a change's failure does. The queue is sent
/// first, so that the copy it brings back has the changes in it. A refused
/// change is said in `dropped` once, here, and the next sync's list starts
/// again.
fn cmd_sync(clock: Clock) -> ExitCode {
    let say = |reply: SyncReply| {
        let failed = !reply.ok;
        let status = emit::json(&reply);
        if failed {
            ExitCode::from(1)
        } else {
            status
        }
    };
    let Some(tok) = token() else {
        return say(SyncReply { error: "no token configured".to_string(), ..SyncReply::default() });
    };
    let mut queue = Queue::open(clock.now);
    let api = Api::new();
    let replayed = replay(&mut queue.commands, |batch| send_commands(&api, &tok, batch));
    if queue.dir.is_some() {
        queue.save();
    }
    queue.note_dropped(&replayed.dropped, clock.now);
    let mut copy: Synced = queue
        .dir
        .as_ref()
        .and_then(|dir| fs::read_to_string(dir.join(SYNCED)).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let mut reply = SyncReply {
        sent: replayed.done.len(),
        queued: queue.commands.len(),
        synced_at: copy.synced_at.clone(),
        tasks: copy.items.len(),
        ..SyncReply::default()
    };
    if let Some(failure) = replayed.failure {
        return say(SyncReply {
            error: status_error(&failure),
            dropped: queue.dropped(false),
            ..reply
        });
    }
    let read = |since: &str| {
        api.post_form("/sync", &tok, &[("sync_token", since), ("resource_types", RESOURCES)])
    };
    let since = if copy.sync_token.is_empty() { "*".to_string() } else { copy.sync_token.clone() };
    let mut answer = read(&since);
    // A token Todoist will not go on from is answered with a 400, which the
    // whole account, asked for again, puts right.
    if since != "*" && matches!(answer, Err(ReqError::Http(400))) {
        copy = Synced::default();
        answer = read("*");
    }
    let merged = answer.and_then(|answer| {
        merge(&mut copy, &answer, clock.now)?;
        Ok(answer.get("full_sync") == Some(&Value::Bool(true)))
    });
    let full = match merged {
        Ok(full) => full,
        Err(failure) => {
            return say(SyncReply {
                error: status_error(&failure),
                dropped: queue.dropped(false),
                ..reply
            })
        }
    };
    let saved = match (&queue.dir, serde_json::to_string(&copy)) {
        (Some(dir), Ok(text)) => write_durable(&dir.join(SYNCED), &text).is_ok(),
        _ => false,
    };
    if !saved {
        return say(SyncReply {
            error: "no record".to_string(),
            dropped: queue.dropped(false),
            ..reply
        });
    }
    if let Some(dir) = &queue.dir {
        prune_answers(dir, SystemTime::now());
    }
    reply.ok = true;
    reply.full = full;
    reply.synced_at = copy.synced_at.clone();
    reply.tasks = copy.items.len();
    reply.dropped = queue.dropped(true);
    say(reply)
}

// ── listings ─────────────────────────────────────────────────────────────────

/// A document that lists something other than tasks: `projects`, `labels`,
/// `sections` and `comments`, each with the keys `Status` closes with.
trait Listing: Serialize + DeserializeOwned + Default {
    fn mark(
        &mut self,
        error: String,
        stale: bool,
        cached_at: String,
        offline: bool,
        synced_at: String,
    );
}

macro_rules! listing {
    ($($doc:ty),*) => {$(
        impl Listing for $doc {
            fn mark(
                &mut self,
                error: String,
                stale: bool,
                cached_at: String,
                offline: bool,
                synced_at: String,
            ) {
                self.configured = true;
                self.error = error;
                self.stale = stale;
                self.cached_at = cached_at;
                self.offline = offline;
                self.synced_at = synced_at;
            }
        }
    )*};
}
listing!(Projects, Labels, Sections, Comments);

/// Print a listing as `print_view` prints a view: what `fetch` finds, kept
/// under `kept_as`; or, where Todoist could not be asked, the newer of the
/// last answer and what `offline` makes of the copy `sync` keeps; or why
/// there is none.
fn print_listing<T: Listing>(
    clock: Clock,
    kept_as: &str,
    fetch: impl FnOnce(&Api, &Token) -> Result<T, ReqError>,
    offline: impl FnOnce(&Synced) -> T,
) -> ExitCode {
    let Some(tok) = token() else {
        return emit::json(&T::default());
    };
    let here = Local::read();
    match fetch(&Api::new(), &tok) {
        Ok(mut listed) => {
            listed.mark(String::new(), false, String::new(), false, here.synced_at());
            keep(kept_as, &listed, clock.now);
            emit::json(&listed)
        }
        Err(error) => {
            let reason = status_error(&error);
            let kept = served::<T>(kept_as, &error);
            let copy = here.copy.as_ref().filter(|_| passing(&error)).filter(|copy| {
                kept.as_ref().is_none_or(|(_, kept_at)| copy.synced_unix >= *kept_at)
            });
            let (mut shown, stale, cached_at, worked_out) = match (copy, kept) {
                (Some(copy), _) => (offline(copy), true, copy.synced_at.clone(), true),
                (None, Some((last, _))) => {
                    let at = serde_json::to_value(&last)
                        .map(|v| text_of(v.get("cached_at")))
                        .unwrap_or_default();
                    (last, true, at, false)
                }
                (None, None) => (T::default(), false, String::new(), false),
            };
            shown.mark(reason, stale, cached_at, worked_out, here.synced_at());
            emit::json(&shown)
        }
    }
}

// ── labels ───────────────────────────────────────────────────────────────────

/// A personal label, as an editor offers it.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Label {
    id: String,
    /// What a task's `labels` names it by.
    name: String,
    /// Todoist's name for the colour, as a project's is.
    color: String,
    favorite: bool,
}

/// What `labels` prints.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Labels {
    configured: bool,
    labels: Vec<Label>,
    error: String,
    stale: bool,
    cached_at: String,
    offline: bool,
    synced_at: String,
}

fn labels_from(raw: &[Value]) -> Vec<Label> {
    raw.iter()
        .filter(|l| l.is_object())
        .map(|l| Label {
            id: text_of(l.get("id")),
            name: text_of(l.get("name")),
            color: text_of(l.get("color")),
            favorite: l.get("is_favorite") == Some(&Value::Bool(true)),
        })
        .collect()
}

/// The account's personal labels, a page of 200, in Todoist's order: what
/// an editor offers to put on a task. A label shared into a project by
/// someone else is not among them, though a task may carry it.
fn cmd_labels(clock: Clock) -> ExitCode {
    print_listing(
        clock,
        "labels.json",
        |api, tok| {
            let data = api.get("/labels", tok, &[("limit", PAGE)])?;
            Ok(Labels { labels: labels_from(task_array(&data, &["results"])), ..Labels::default() })
        },
        |copy| Labels { labels: labels_from(&copy.listed(&copy.labels)), ..Labels::default() },
    )
}

// ── sections ─────────────────────────────────────────────────────────────────

/// A section of a project.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Section {
    id: String,
    name: String,
    project_id: String,
}

/// What `sections` prints.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Sections {
    configured: bool,
    sections: Vec<Section>,
    error: String,
    stale: bool,
    cached_at: String,
    offline: bool,
    synced_at: String,
}

fn sections_from(raw: &[Value]) -> Vec<Section> {
    raw.iter()
        .filter(|s| s.is_object())
        .map(|s| Section {
            id: text_of(s.get("id")),
            name: text_of(s.get("name")),
            project_id: text_of(s.get("project_id")),
        })
        .collect()
}

/// One project's sections, or every project's where none is named, a page
/// of 200, in Todoist's order: where an editor can move a task to. A
/// project's id is held to what a task's is, as `project` holds it, since
/// it names the file the answer is kept in.
fn cmd_sections(project_id: Option<&str>, clock: Clock) -> ExitCode {
    let project_id = project_id.unwrap_or("").trim().to_string();
    if !project_id.is_empty() && !task_id_ok(&project_id) {
        return emit::json(&Sections {
            configured: token().is_some(),
            error: "not a project id".to_string(),
            ..Sections::default()
        });
    }
    let kept_as = if project_id.is_empty() {
        "sections.json".to_string()
    } else {
        format!("sections-{project_id}.json")
    };
    print_listing(
        clock,
        &kept_as,
        |api, tok| {
            let mut params = vec![("limit", PAGE)];
            if !project_id.is_empty() {
                params.push(("project_id", project_id.as_str()));
            }
            let data = api.get("/sections", tok, &params)?;
            Ok(Sections {
                sections: sections_from(task_array(&data, &["results"])),
                ..Sections::default()
            })
        },
        |copy| {
            let mut sections = sections_from(&copy.listed(&copy.sections));
            sections.retain(|s| project_id.is_empty() || s.project_id == project_id);
            Sections { sections, ..Sections::default() }
        },
    )
}

// ── comments ─────────────────────────────────────────────────────────────────

/// A comment on a task.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Comment {
    id: String,
    /// Its text, as written, Markdown and all.
    content: String,
    /// When it was posted, as Todoist sends it: an instant in UTC,
    /// `2026-12-03T22:30:00.000000Z`.
    posted_at: String,
    /// The name of a file attached to it, and empty where none is.
    file_name: String,
}

/// What `comments` prints.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Comments {
    configured: bool,
    comments: Vec<Comment>,
    error: String,
    stale: bool,
    cached_at: String,
    offline: bool,
    synced_at: String,
}

fn comments_from(raw: &[Value]) -> Vec<Comment> {
    raw.iter()
        .filter(|c| c.is_object() && c.get("is_deleted") != Some(&Value::Bool(true)))
        .map(|c| Comment {
            id: text_of(c.get("id")),
            content: text_of(c.get("content")),
            posted_at: text_of(c.get("posted_at")),
            file_name: c
                .get("file_attachment")
                .map(|f| text_of(f.get("file_name")))
                .unwrap_or_default(),
        })
        .collect()
}

/// A task's comments, the oldest first, a page of 200.
///
/// The id is held to what `task_id_ok` takes before anything is sent, as
/// `project`'s is, and one that is not an id is said in `error`, with exit
/// 0, as a view says it.
fn cmd_comments(task_id: Option<&str>, clock: Clock) -> ExitCode {
    let task_id = task_id.unwrap_or("").trim().to_string();
    if !task_id_ok(&task_id) {
        return emit::json(&Comments {
            configured: token().is_some(),
            error: if task_id.is_empty() { "no task" } else { "not a task id" }.to_string(),
            ..Comments::default()
        });
    }
    let by_posting = |mut comments: Vec<Comment>| {
        comments.sort_by(|a, b| a.posted_at.cmp(&b.posted_at));
        comments
    };
    print_listing(
        clock,
        &format!("comments-{task_id}.json"),
        |api, tok| {
            let data =
                api.get("/comments", tok, &[("task_id", task_id.as_str()), ("limit", PAGE)])?;
            Ok(Comments {
                comments: by_posting(comments_from(task_array(&data, &["results"]))),
                ..Comments::default()
            })
        },
        |copy| {
            let notes: Vec<Value> = copy
                .notes
                .values()
                .filter(|n| text_of(n.get("item_id")) == task_id)
                .cloned()
                .collect();
            Comments { comments: by_posting(comments_from(&notes)), ..Comments::default() }
        },
    )
}

/// Read what `edit --stdin` and `comment` are given on stdin: MAX_STDIN
/// bytes at most, as UTF-8. `None`, with why, for more or for what is not
/// text.
///
/// Stdin, and not the command line, because a process's arguments are
/// anybody's on the machine to read, in /proc/<pid>/cmdline and in `ps`,
/// and a task's words or a comment are the account's. Stdin is not.
fn read_stdin(what: &str) -> Result<String, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    io::stdin()
        .lock()
        .take(MAX_STDIN + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| format!("{what} could not read stdin"))?;
    if bytes.len() as u64 > MAX_STDIN {
        return Err(format!("{what} takes {MAX_STDIN} bytes on stdin at most"));
    }
    String::from_utf8(bytes).map_err(|_| format!("{what}'s stdin is not UTF-8 text"))
}

/// Add a comment to a task, its text on stdin.
///
/// `note_add`, a Sync command with a UUID and a `temp_id`, queued where
/// Todoist cannot be reached, as every change `commit` makes is. The answer
/// is `{"ok": true, "id": <the comment's>}` where Todoist says which it
/// made. The text is the whole of stdin, its ends trimmed and nothing else
/// changed, a newline in it kept; empty, or past Todoist's 15000
/// characters, it is refused before anything is sent.
fn cmd_comment(task_id: Option<&str>, words: &[String], clock: Clock) -> ExitCode {
    let task_id = task_id.unwrap_or("").trim();
    let Some(tok) = token() else {
        return emit::failure("no token configured");
    };
    if !task_id_ok(task_id) {
        return emit::failure("comment needs a task id");
    }
    if !words.is_empty() {
        return emit::failure("comment reads its text from stdin, and takes only a task id");
    }
    let text = match read_stdin("comment") {
        Ok(text) => text.trim().to_string(),
        Err(why) => return emit::failure(why),
    };
    if text.is_empty() {
        return emit::failure("comment needs some text on stdin");
    }
    if text.chars().count() > MAX_COMMENT {
        return emit::failure(format!("a comment is {MAX_COMMENT} characters at most"));
    }
    let add = Command::making(
        "note_add",
        serde_json::json!({ "item_id": task_id, "content": text }),
        "comment",
        task_id,
    );
    commit(&tok, vec![add], "could not add the comment", true, clock.now)
}

// ── filter ───────────────────────────────────────────────────────────────────

/// The longest query Todoist takes, from its reference's *Get Tasks By
/// Filter*.
const MAX_QUERY: usize = 1024;

/// The tasks a Todoist filter finds, a page of 200, by day, as `status`
/// prints them: a saved filter's query, or one typed, `#Work & p1`.
///
/// The query is Todoist's to read, in English, and one it cannot read is
/// a 400, said in `error` as `http 400`. Kept as `filter-<hash>.json`, by
/// a hash of the query, and served stale as a view is; never worked out
/// from the copy `sync` keeps, since only Todoist reads its filters.
fn cmd_filter(query: &str, clock: Clock) -> ExitCode {
    let query = query.trim();
    let refused = |error: &str| {
        emit::json(&Status {
            configured: token().is_some(),
            error: error.to_string(),
            ..Status::default()
        })
    };
    if query.is_empty() {
        return refused("filter needs a query");
    }
    if query.chars().count() > MAX_QUERY {
        return refused("a filter is 1024 characters at most");
    }
    print_view(
        MAX_PAGE,
        by_day,
        clock,
        &format!("filter-{:016x}.json", fnv1a(query)),
        |api, tok| {
            fetch_filter_with(query, clock.offset, |path, params| api.get(path, tok, params))
        },
        None,
    )
}

/// FNV-1a, 64 bits: a file's name for a query, which is the person's
/// words and is not put in a file name itself.
fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

// ── edit ─────────────────────────────────────────────────────────────────────

/// The fields `edit` takes, as `--<field> <value>`, `--<field>=<value>` or
/// keys of the JSON object `--stdin` reads.
const EDIT_FIELDS: [&str; 8] =
    ["content", "description", "due", "project", "section", "labels", "priority", "deadline"];

/// `edit`'s words, in the order typed: the task's id, each field's value,
/// and whether `--stdin` was given.
///
/// A field takes the word after it whatever that word is, so that
/// `--content -x` is content that begins with a dash, and `--content=` is
/// a value of nothing. A field given twice, a flag `edit` does not take, a
/// field with no word after it, and a second id are each refused, with
/// nothing sent: a mistyped field is a change the person did not ask for.
fn edit_words(words: &[String]) -> Result<(String, BTreeMap<String, Value>, bool), String> {
    let mut id: Option<String> = None;
    let mut fields = BTreeMap::new();
    let mut stdin = false;
    let mut words = words.iter();
    while let Some(word) = words.next() {
        if word == "--stdin" {
            stdin = true;
            continue;
        }
        if let Some(flag) = word.strip_prefix("--") {
            let (name, value) = match flag.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (flag, None),
            };
            if !EDIT_FIELDS.contains(&name) {
                return Err(format!("edit does not take --{name}"));
            }
            let value = match value {
                Some(value) => value,
                None => {
                    words.next().cloned().ok_or_else(|| format!("edit's --{name} needs a value"))?
                }
            };
            if fields.insert(name.to_string(), Value::String(value)).is_some() {
                return Err(format!("edit was given --{name} twice"));
            }
            continue;
        }
        if id.is_some() {
            return Err(
                "edit takes one task id; its words go in --content, or on stdin".to_string()
            );
        }
        id = Some(word.trim().to_string());
    }
    Ok((id.unwrap_or_default(), fields, stdin))
}

/// The fields of the JSON object `--stdin` read, put beside the flags'. A
/// key `edit` does not take, and one a flag gave too, is refused; a null
/// is `none` for the four fields that take it.
fn stdin_fields(fields: &mut BTreeMap<String, Value>, text: &str) -> Result<(), String> {
    let Ok(Value::Object(given)) = serde_json::from_str::<Value>(text) else {
        return Err("edit's stdin is a JSON object of the fields to change".to_string());
    };
    for (name, value) in given {
        if !EDIT_FIELDS.contains(&name.as_str()) {
            return Err(format!("edit's stdin does not take {name}"));
        }
        let value = match value {
            Value::Null if ["due", "section", "labels", "deadline"].contains(&name.as_str()) => {
                Value::String("none".to_string())
            }
            other => other,
        };
        if fields.insert(name.clone(), value).is_some() {
            return Err(format!("edit was given {name} twice"));
        }
    }
    Ok(())
}

/// The changes `edit` makes, read from its fields: an `item_update`'s
/// fields, and where the task goes.
#[derive(Debug, Default, PartialEq)]
struct EditPlan {
    update: serde_json::Map<String, Value>,
    /// To a project, a section, or out of its section: `item_move` takes
    /// one place at a time.
    to: Option<Place>,
}

#[derive(Debug, Clone, PartialEq)]
enum Place {
    Project(String),
    Section(String),
    /// Out of its section, to the top of its own project, which is the one
    /// place `item_move` has no single field for.
    NoSection,
}

/// The words a field's value is, where it is a string.
fn field_text(name: &str, value: &Value) -> Result<String, String> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Number(n) if name == "priority" => Ok(n.to_string()),
        _ => Err(format!("edit's {name} is text")),
    }
}

/// Whether a value is the one word `none`, in any case.
fn is_none(text: &str) -> bool {
    text.trim().eq_ignore_ascii_case("none")
}

/// Read `edit`'s fields into the changes it makes, or why they will not be.
///
/// `due` is words Todoist's own parser reads, `every monday 9am` among
/// them, in English, or `none`; `deadline` a day, `YYYY-MM-DD`, or `none`;
/// `labels` names split by commas, a list in `--stdin`'s JSON, or `none`
/// for no labels; `priority` as `priority` takes it; `project` and
/// `section` ids, and `section` `none` for out of its section. `content`
/// is a task's words and cannot be empty; `description` can, which takes
/// it away.
fn edit_plan(fields: &BTreeMap<String, Value>) -> Result<EditPlan, String> {
    let mut plan = EditPlan::default();
    if fields.is_empty() {
        return Err("edit needs something to change".to_string());
    }
    for (name, value) in fields {
        let name = name.as_str();
        let set = match name {
            "content" => {
                let text = field_text(name, value)?.trim().to_string();
                if text.is_empty() {
                    return Err("edit's content cannot be empty".to_string());
                }
                Value::String(text)
            }
            "description" => Value::String(field_text(name, value)?),
            "due" => {
                let text = field_text(name, value)?.trim().to_string();
                if is_none(&text) {
                    Value::Null
                } else if text.is_empty() || text.chars().count() > 255 {
                    return Err(
                        "edit's due takes words Todoist reads as a date, or none".to_string()
                    );
                } else {
                    serde_json::json!({ "string": text, "lang": "en" })
                }
            }
            "deadline" => {
                let text = field_text(name, value)?.trim().to_string();
                if is_none(&text) {
                    Value::Null
                } else {
                    match parse_due_date(&text).filter(|_| text.chars().count() == 10) {
                        Some(day) => serde_json::json!({ "date": date_text(day) }),
                        None => return Err("edit's deadline takes YYYY-MM-DD, or none".to_string()),
                    }
                }
            }
            "labels" => {
                let names: Vec<String> = match value {
                    Value::Array(names) => names
                        .iter()
                        .map(|n| n.as_str().map(|n| n.trim().to_string()).ok_or(()))
                        .collect::<Result<_, _>>()
                        .map_err(|()| "edit's labels are names".to_string())?,
                    Value::String(text) if is_none(text) => Vec::new(),
                    Value::String(text) => text.split(',').map(|n| n.trim().to_string()).collect(),
                    _ => return Err("edit's labels are names".to_string()),
                };
                if names.iter().any(String::is_empty) {
                    return Err("edit's labels are names split by commas, or none".to_string());
                }
                let mut unique: Vec<String> = Vec::new();
                for label in names {
                    if !unique.contains(&label) {
                        unique.push(label);
                    }
                }
                Value::from(unique)
            }
            "priority" => match priority_level(&field_text(name, value)?) {
                Some(level) => Value::from(api_priority(level)),
                None => {
                    return Err("edit's priority takes 1, 2, 3 or 4, or p1 to p4, p1 the highest"
                        .to_string())
                }
            },
            "project" | "section" => {
                let text = field_text(name, value)?.trim().to_string();
                let place = if name == "section" && is_none(&text) {
                    Place::NoSection
                } else if !task_id_ok(&text) || is_none(&text) {
                    // A task is always in a project, so a project of none
                    // is no place, and not an id.
                    return Err(format!("edit's {name} takes an id"));
                } else if name == "project" {
                    Place::Project(text)
                } else {
                    Place::Section(text)
                };
                plan.to = match (plan.to.take(), place) {
                    (None, place) => Some(place),
                    // Out of a section and into a project is the top of
                    // that project: the project says it all.
                    (Some(Place::NoSection), Place::Project(p))
                    | (Some(Place::Project(p)), Place::NoSection) => Some(Place::Project(p)),
                    _ => {
                        return Err(
                            "edit moves a task to a project or to a section, not both".to_string()
                        )
                    }
                };
                continue;
            }
            _ => return Err(format!("edit does not take {name}")),
        };
        plan.update.insert(name.to_string(), set);
    }
    Ok(plan)
}

/// A task read for a change that depends on what it is: from Todoist where
/// it can be asked, and from the copy `sync` keeps, with the queued changes
/// made to it, where it cannot, so that a change can be queued offline.
/// A refusal is said as it is, as a view says one.
fn look_up(api: &Api, tok: &Token, id: &str, offset: UtcOffset) -> Result<Task, ReqError> {
    let here = Local::read();
    match api.get(&format!("/tasks/{id}"), tok, &[]) {
        Ok(task) => {
            let tasks = here.applied(normalise(std::slice::from_ref(&task), offset), offset);
            tasks.into_iter().next().ok_or(ReqError::BadBody("JSONDecodeError"))
        }
        Err(error) if passing(&error) => {
            let copy = here.copy.as_ref().ok_or_else(|| again_error(&error))?;
            let tasks = here.applied(copy.tasks(offset), offset);
            tasks.into_iter().find(|t| t.id == id).ok_or(error)
        }
        Err(error) => Err(error),
    }
}

/// The same failure again, which `ReqError` does not derive.
fn again_error(error: &ReqError) -> ReqError {
    match error {
        ReqError::Http(code) => ReqError::Http(*code),
        ReqError::Unreachable(kind) => ReqError::Unreachable(kind),
        ReqError::BadBody(kind) => ReqError::BadBody(kind),
    }
}

/// Change a task: its words, description, date, deadline, labels, priority,
/// project or section, any of them at once.
///
/// One `item_update` for the fields, then one `item_move` for a project or
/// a section, the reference's *Update a task* saying moving is not an
/// update's. Both Sync commands, with UUIDs, sent together and queued
/// together where Todoist cannot be reached. Only `--section none` reads
/// the task first, for the project it stays in; everything else is
/// refused, or sent, from what was given. Text goes on stdin, as `--stdin`'s
/// JSON, since a process's arguments are anybody's on the machine to read.
fn cmd_edit(words: &[String], clock: Clock) -> ExitCode {
    let Some(tok) = token() else {
        return emit::failure("no token configured");
    };
    let (id, mut fields, stdin) = match edit_words(words) {
        Ok(read) => read,
        Err(why) => return emit::failure(why),
    };
    if !task_id_ok(&id) {
        return emit::failure("edit needs a task id");
    }
    if stdin {
        let read = read_stdin("edit").and_then(|text| stdin_fields(&mut fields, &text));
        if let Err(why) = read {
            return emit::failure(why);
        }
    }
    let plan = match edit_plan(&fields) {
        Ok(plan) => plan,
        Err(why) => return emit::failure(why),
    };
    let api = Api::new();
    let mut commands = Vec::new();
    if !plan.update.is_empty() {
        commands.push(Command::new(
            "item_update",
            update_args(&id, Value::Object(plan.update)),
            "edit",
            &id,
        ));
    }
    let to = match plan.to {
        Some(Place::NoSection) => match look_up(&api, &tok, &id, clock.offset) {
            // In no section already: nothing to move.
            Ok(task) if task.section_id.is_empty() => None,
            Ok(task) => Some(serde_json::json!({ "id": id, "project_id": task.project_id })),
            Err(error) => {
                return emit::failure(format!("could not read the task: {}", status_error(&error)))
            }
        },
        Some(Place::Project(project)) => {
            Some(serde_json::json!({ "id": id, "project_id": project }))
        }
        Some(Place::Section(section)) => {
            Some(serde_json::json!({ "id": id, "section_id": section }))
        }
        None => None,
    };
    if let Some(args) = to {
        commands.push(Command::new("item_move", args, "edit", &id));
    }
    if commands.is_empty() {
        return emit::success_with("it is in no section");
    }
    commit(&tok, commands, "could not edit the task", true, clock.now)
}

// ── schedule ─────────────────────────────────────────────────────────────────

/// The longest block `schedule` gives a task, in minutes: a day, as long
/// as Todoist's own apps let a duration be set (its reference's *Tasks*).
const MAX_BLOCK: i64 = 24 * 60;

/// A start, `YYYY-MM-DDTHH:MM`, or the same with a space for the `T`, on
/// this machine's clock: `None` for anything else.
fn block_start(when: &str) -> Option<PrimitiveDateTime> {
    let when = when.trim().replacen(' ', "T", 1);
    if when.chars().count() != 16 {
        return None;
    }
    let date = parse_due_date(&when)?;
    let clock = parse_clock(&format!("{when}:00"))?;
    Some(PrimitiveDateTime::new(date, clock))
}

/// The update that puts a task in a block: due at `start`, a floating time
/// on the person's clock as Todoist's *Due dates* writes one,
/// `YYYY-MM-DDTHH:MM:SS`, and `minutes` long.
fn block_body(start: PrimitiveDateTime, minutes: i64) -> Value {
    serde_json::json!({
        "due": { "date": format!("{}T{}:00", date_text(start.date()), hh_mm(start.time())) },
        "duration": { "amount": minutes, "unit": "minute" },
    })
}

/// Why `schedule` and `unschedule` leave a repeating task alone: a date
/// set from a date, its reference says, "does not allow you to create
/// recurring due dates", so a block would end the repetition.
const REPEATING_BLOCK: &str = "a repeating task's date is its rule, so it is scheduled in Todoist";

/// Put a task in a time block: due at a start, for so many minutes, what a
/// calendar draws and drags.
///
/// The task is read first, as `postpone` reads it, and a repeating one is
/// refused. One `item_update`, with a UUID, queued where Todoist cannot be
/// reached; read from the copy `sync` keeps then, and refused where the
/// copy does not hold it. The start is a floating time, on whatever clock
/// the person is on, which is what a block on a calendar means: a task
/// fixed to a zone becomes floating.
fn cmd_schedule(task_id: Option<&str>, words: &[String], clock: Clock) -> ExitCode {
    let task_id = task_id.unwrap_or("").trim();
    let Some(tok) = token() else {
        return emit::failure("no token configured");
    };
    if !task_id_ok(task_id) {
        return emit::failure("schedule needs a task id");
    }
    let usage = "schedule takes a start, YYYY-MM-DDTHH:MM, and minutes from 1 to 1440";
    let Some((minutes, when)) = words.split_last() else {
        return emit::failure(usage);
    };
    let minutes = minutes.trim().parse::<i64>().ok().filter(|m| (1..=MAX_BLOCK).contains(m));
    let (Some(minutes), Some(start)) = (minutes, block_start(&when.join(" "))) else {
        return emit::failure(usage);
    };
    let api = Api::new();
    let task = match look_up(&api, &tok, task_id, clock.offset) {
        Ok(task) => task,
        Err(error) => {
            return emit::failure(format!("could not read the task: {}", status_error(&error)))
        }
    };
    if task.recurring {
        return emit::failure(REPEATING_BLOCK);
    }
    let update = Command::new(
        "item_update",
        update_args(task_id, block_body(start, minutes)),
        "schedule",
        task_id,
    );
    commit(&tok, vec![update], "could not schedule the task", true, clock.now)
}

/// The update that takes a task out of its block: due on the day it fell
/// on, with no time, and no duration. Only what it has is taken: `None`
/// where it has neither a time nor a duration.
fn unblock_body(task: &Task) -> Option<Value> {
    if task.time.is_empty() && task.duration == 0 {
        return None;
    }
    let mut body = serde_json::json!({ "duration": null });
    if !task.time.is_empty() {
        body["due"] = serde_json::json!({ "date": task.day });
    }
    Some(body)
}

/// Take a task out of its time block: its day kept, its time and duration
/// taken away. The day is the one it falls on by this machine's clock, as
/// `day` says, a time fixed to a zone among them.
///
/// Read first, as `schedule` reads it; a repeating task refused; one with
/// neither a time nor a duration sent nothing, `{"ok": true, "message":
/// "it has no time"}`.
fn cmd_unschedule(task_id: Option<&str>, clock: Clock) -> ExitCode {
    let task_id = task_id.unwrap_or("").trim();
    let Some(tok) = token() else {
        return emit::failure("no token configured");
    };
    if !task_id_ok(task_id) {
        return emit::failure("unschedule needs a task id");
    }
    let api = Api::new();
    let task = match look_up(&api, &tok, task_id, clock.offset) {
        Ok(task) => task,
        Err(error) => {
            return emit::failure(format!("could not read the task: {}", status_error(&error)))
        }
    };
    if task.recurring {
        return emit::failure(REPEATING_BLOCK);
    }
    let Some(body) = unblock_body(&task) else {
        return emit::success_with("it has no time");
    };
    let update = Command::new("item_update", update_args(task_id, body), "unschedule", task_id);
    commit(&tok, vec![update], "could not unschedule the task", true, clock.now)
}

// ── check ────────────────────────────────────────────────────────────────────

/// What to do when there is no token.
///
/// `install -m600 /dev/null` rather than `touch`: the file is created with the
/// right mode in one step, so there is no window where a token pasted into it
/// sits in a world-readable file.
fn no_token_report(config_root: &std::path::Path) -> String {
    format!(
        "no token configured\n\
         \x20 Todoist > Settings > Integrations > Developer > API token\n\
         \x20 then:  install -m600 /dev/null {}/quickshell/todoist-token\n\
         \x20        and paste it in, or set todoistToken in Settings\n",
        config_root.display()
    )
}

/// Where the token came from, and how long it is. Never what it is.
///
/// `open` is the token file where other accounts can read it, which is said
/// with the command that closes it: the file is the one place the token can
/// be kept private, and `install -m600` is what this report asks it be made
/// with, but a file made with `echo` or by an editor takes the umask's mode,
/// 0644 on most machines, and then the token it holds -- full access to the
/// account -- is anybody's on the machine.
fn token_report(source: &str, chars: usize, open: Option<&Path>) -> String {
    let mut out = format!("token: present ({source}, {chars} chars)\n");
    if source == "settings.json" {
        out.push_str(
            "  note: a token file at ~/.config/quickshell/todoist-token can be\n\
             \x20       chmod 600, but settings.json cannot be relied on to stay private\n",
        );
    }
    if let Some(path) = open {
        out.push_str(&format!(
            "  note: other accounts can read the token file; close it with\n\
             \x20       chmod 600 {}\n",
            path.display()
        ));
    }
    out
}

/// The token file, where it is the source and its mode lets an account
/// other than its owner read it.
fn token_file_open(path: &Path) -> Option<&Path> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(path).ok()?;
    (meta.is_file() && meta.mode() & 0o077 != 0).then_some(path)
}

/// The one verb whose stdout is not JSON, and deliberately so: nothing parses
/// it. `check` exists to be read by a person in a terminal, and the exit code
/// is what says whether the token works.
fn write_text(text: &str) {
    let stdout = io::stdout();
    let mut lock = stdout.lock();
    if let Err(e) = lock.write_all(text.as_bytes()).and_then(|()| lock.flush()) {
        // A closed pipe means the caller stopped reading, which is not a
        // failure worth reporting -- but the exit code still has to be right.
        if e.kind() != io::ErrorKind::BrokenPipe {
            eprintln!("jayos-todoist: could not write the report: {e}");
        }
    }
}

fn cmd_check(clock: Clock) -> ExitCode {
    let Some(tok) = token() else {
        write_text(&no_token_report(&paths::config_root()));
        return ExitCode::from(1);
    };

    // The same path `token()` uses, so `check` cannot report a different source
    // from the one actually read -- which it did when this hardcoded the
    // default location and ignored QS_TODOIST_TOKEN_FILE.
    //
    // It still reports "token file" for a file that exists but is empty, where
    // the token in hand came from settings.json. Left as it was: the fix is a
    // second read of a file that has already been read once, and the case is a
    // half-finished setup rather than a working one.
    let path = token_file_path();
    let source = if path.is_file() { "token file" } else { "settings.json" };
    let open = if source == "token file" { token_file_open(&path) } else { None };
    write_text(&token_report(source, tok.len_chars(), open));

    // Printed as it goes rather than assembled and printed at the end: this
    // request can take fifteen seconds, and the lines above are what tell the
    // person the wait is the network rather than the token.
    match fetch_tasks(&Api::new(), &tok, clock.offset) {
        Err(ReqError::Http(code)) => {
            let reason = if code == 401 || code == 403 {
                "unauthorised".to_string()
            } else {
                code.to_string()
            };
            write_text(&format!("  request failed: {reason}\n"));
            ExitCode::from(1)
        }
        Err(error) => {
            write_text(&format!("  unreachable: {}\n", error.kind()));
            ExitCode::from(1)
        }
        Ok(tasks) => {
            let overdue = tasks.iter().filter(|t| is_overdue(t, clock.today)).count();
            write_text(&format!(
                "  {} task(s) due today or overdue, {overdue} overdue\n",
                tasks.len()
            ));
            ExitCode::SUCCESS
        }
    }
}

fn main() -> ExitCode {
    let clock = Clock::read();
    let args = Args::from_env();
    match args.command_or("status") {
        "status" => cmd_status(clock),
        // One argument in every call site, but joined the way the Python's
        // `" ".join(args.task_id)` was, so a shell caller that forgot to quote
        // still gets the text it typed.
        "complete" => cmd_complete(args.positional(0), clock),
        "add" => cmd_add(&args.rest().join(" "), args.value("project")),
        "search" => cmd_search(&args.rest().join(" "), clock),
        "check" => cmd_check(clock),
        "upcoming" => cmd_upcoming(args.positional_number(0, 7), clock),
        "project" => cmd_project(args.positional(0), clock),
        "projects" => cmd_projects(clock),
        "reopen" => cmd_reopen(args.positional(0), clock),
        // The words after the id, joined, so that `postpone <id> next week`
        // reads as it is typed.
        "postpone" => cmd_postpone(args.positional(0), &after_the_id(&args), clock),
        "due-soon" => cmd_due_soon(args.positional_number(0, 10), clock),
        "matrix" => cmd_matrix(args.positional_number(0, 7), clock),
        "calendar" => cmd_calendar(args.positional_number(0, CALENDAR_DAYS), clock),
        // Joined as postpone's are, so that a level with a word after it is
        // no level and is refused, rather than set with the word dropped.
        "priority" => cmd_priority(args.positional(0), &after_the_id(&args), clock),
        "review" => cmd_review(clock),
        // From argv as typed, not from `args`: `subtask_args` says why.
        "subtask" => cmd_subtask(&subtask_args(&after_the_verb(cli::argv_lossy())), clock),
        "delete" => cmd_delete(args.positional(0), clock),
        // From argv as typed, as `subtask`'s are: a field takes the word
        // after it whatever it is, a leading dash among it.
        "edit" => cmd_edit(&after_the_verb(cli::argv_lossy()), clock),
        "comments" => cmd_comments(args.positional(0), clock),
        "comment" => cmd_comment(args.positional(0), args.rest().get(1..).unwrap_or(&[]), clock),
        "labels" => cmd_labels(clock),
        "sections" => cmd_sections(args.positional(0), clock),
        // From argv as typed: a query's words are Todoist's to read, and
        // `Args` would take one that begins `--` for a flag and drop it.
        "filter" => cmd_filter(&after_the_verb(cli::argv_lossy()).join(" "), clock),
        "schedule" => cmd_schedule(args.positional(0), args.rest().get(1..).unwrap_or(&[]), clock),
        "unschedule" => cmd_unschedule(args.positional(0), clock),
        "sync" => cmd_sync(clock),
        other => emit::unknown_command(
            &args.program,
            other,
            &[
                "status",
                "complete",
                "check",
                "add",
                "search",
                "upcoming",
                "project",
                "projects",
                "reopen",
                "postpone",
                "due-soon",
                "matrix",
                "calendar",
                "priority",
                "review",
                "subtask",
                "delete",
                "edit",
                "comments",
                "comment",
                "labels",
                "sections",
                "filter",
                "schedule",
                "unschedule",
                "sync",
            ],
        ),
    }
}

/// The words after a verb's task id, joined by a space.
fn after_the_id(args: &Args) -> String {
    args.rest().get(1..).unwrap_or(&[]).join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::{Month, Weekday};

    /// Every shape a request can fail in, once each.
    fn failures() -> Vec<ReqError> {
        vec![
            ReqError::Http(500),
            ReqError::Http(404),
            ReqError::Http(401),
            ReqError::Unreachable("URLError"),
            ReqError::Unreachable("TimeoutError"),
            ReqError::BadBody("JSONDecodeError"),
        ]
    }

    fn same_failure(a: &ReqError, b: &ReqError) -> bool {
        match (a, b) {
            (ReqError::Http(x), ReqError::Http(y)) => x == y,
            (ReqError::Unreachable(x), ReqError::Unreachable(y))
            | (ReqError::BadBody(x), ReqError::BadBody(y)) => x == y,
            _ => false,
        }
    }

    /// The same failure again, which `ReqError` does not derive, since
    /// nothing outside these tests has to make one twice.
    fn again(failure: &ReqError) -> ReqError {
        match failure {
            ReqError::Http(c) => ReqError::Http(*c),
            ReqError::Unreachable(k) => ReqError::Unreachable(k),
            ReqError::BadBody(k) => ReqError::BadBody(k),
        }
    }

    #[test]
    fn the_fetch_asks_v1s_filter_in_v1s_spelling_a_page_of_200() {
        let mut asked = Vec::new();
        let tasks = fetch_tasks_with(UtcOffset::UTC, |path, params| {
            asked.push((
                path.to_string(),
                params
                    .to_vec()
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect::<Vec<_>>(),
            ));
            Ok(serde_json::json!({ "results": [{ "id": "7", "content": "post it" }] }))
        })
        .expect("an answer");
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].id, "7");
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].0, "/tasks/filter");
        assert_eq!(
            asked[0].1,
            vec![
                ("query".to_string(), "today | overdue".to_string()),
                ("lang".to_string(), "en".to_string()),
                ("limit".to_string(), "200".to_string())
            ]
        );
    }

    #[test]
    fn a_fetch_that_fails_is_asked_once_and_says_why_as_it_came() {
        for failure in failures() {
            let mut asked = 0;
            let expected = format!("{failure:?}");
            let got = fetch_tasks_with(UtcOffset::UTC, |_, _| {
                asked += 1;
                Err(match &failure {
                    ReqError::Http(c) => ReqError::Http(*c),
                    ReqError::Unreachable(k) => ReqError::Unreachable(k),
                    ReqError::BadBody(k) => ReqError::BadBody(k),
                })
            });
            assert_eq!(asked, 1, "{expected} was asked {asked} times");
            match got {
                Err(e) => assert!(same_failure(&e, &failure), "{expected} came back as {e:?}"),
                Ok(_) => panic!("{expected} came back as tasks"),
            }
        }
    }

    #[test]
    fn a_close_that_fails_is_sent_once_and_kept_unless_todoist_refused_it() {
        for failure in failures() {
            let mut queue = vec![Command::new(
                "item_close",
                serde_json::json!({ "id": "6X7rM8997g3RQmvh" }),
                "complete",
                "6X7rM8997g3RQmvh",
            )];
            let mut asked = Vec::new();
            let replayed = replay(&mut queue, |batch| {
                asked.push(batch.to_vec());
                Err(again(&failure))
            });
            assert_eq!(asked.len(), 1, "{failure:?}");
            assert_eq!(asked[0][0]["type"], "item_close", "{failure:?}");
            assert_eq!(asked[0][0]["args"], serde_json::json!({ "id": "6X7rM8997g3RQmvh" }));
            // A 404 is the request refused, which ran nothing: dropped, and
            // said. Every other failure may have run it, or can be put
            // right, and keeps it.
            let refused = matches!(failure, ReqError::Http(404));
            assert_eq!(queue.is_empty(), refused, "{failure:?}");
            assert_eq!(replayed.dropped.len(), usize::from(refused), "{failure:?}");
        }
    }

    /// The seams above count what `fetch_tasks_with` and `replay` ask,
    /// and not what their callers might ask beside them; this reads the code
    /// for a second host anywhere in it. Comment lines are dropped first, as
    /// the tree's greps over code drop them, since the comments name rest/v2 to
    /// say why it is gone.
    /// This file with its comment lines dropped, as the tree's greps over code
    /// drop them, since the comments name what the code must not.
    fn code() -> String {
        include_str!("jayos-todoist.rs")
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_code_names_one_todoist_host() {
        let code = code();
        // Spelt in two halves, so that this test is not the second host.
        let old_api = concat!("rest", "/v2");
        let host = concat!("https://", "api.todoist.com");
        assert!(!code.contains(old_api), "the code names {old_api}");
        assert_eq!(code.matches(host).count(), 1, "the code names {host} more than once");
    }

    /// `Clock` says why the offset is read before any request. No test here
    /// can make ureq's resolver thread outlive a request on demand, so this
    /// reads the code for the order instead: the offset is read in one
    /// place, `Clock::read`, which is called in one place, the first line of
    /// `main`, before the arguments are even parsed. Each name is spelt in
    /// halves, so that this test is not a second reader.
    #[test]
    fn the_clock_is_read_once_before_any_request() {
        let code = code();
        let read = concat!("current_local", "_offset");
        assert_eq!(code.matches(read).count(), 1, "{read} is called more than once");
        let call = concat!("Clock::", "read()");
        assert_eq!(code.matches(call).count(), 1, "{call} is called more than once");
        let main = code.split(concat!("fn ", "main() -> ExitCode {")).nth(1).expect("a main");
        let first = main.lines().map(str::trim).find(|line| !line.is_empty());
        assert_eq!(first, Some(concat!("let clock = ", "Clock::", "read();")));
    }

    #[test]
    fn a_stand_in_is_taken_only_on_this_machine() {
        for (value, base) in [
            ("http://127.0.0.1:8080/api/v1", "http://127.0.0.1:8080/api/v1"),
            ("http://127.0.0.1:8080/api/v1/", "http://127.0.0.1:8080/api/v1"),
            ("http://[::1]:1/api/v1", "http://[::1]:1/api/v1"),
            ("http://localhost:65535", "http://localhost:65535"),
        ] {
            assert_eq!(loopback_base(value).as_deref(), Some(base), "{value}");
        }
        for value in [
            "",
            "https://api.example.com/api/v1",
            "https://127.0.0.1:8080/api/v1",
            "http://127.0.0.1/api/v1",
            "http://127.0.0.1:/api/v1",
            "http://127.0.0.1:123456/api/v1",
            "http://127.0.0.1:8080@example.com/api/v1",
            "http://127.0.0.1:8080.example.com/api/v1",
            "http://127.0.0.2:8080/api/v1",
            "http://localhost.example.com:8080/api/v1",
            "http://127.0.0.1:8080/api/v1?token=x",
            "http://127.0.0.1:8080/api/v1#x",
            " http://127.0.0.1:8080/api/v1",
        ] {
            assert_eq!(loopback_base(value), None, "{value}");
        }
    }

    #[test]
    fn a_retry_after_is_whole_seconds_or_one() {
        assert_eq!(retry_after(Some("3")), Duration::from_secs(3));
        assert_eq!(retry_after(Some(" 0 ")), Duration::from_secs(0));
        assert_eq!(retry_after(None), Duration::from_secs(1));
        assert_eq!(retry_after(Some("Wed, 21 Oct 2026 07:28:00 GMT")), Duration::from_secs(1));
        assert_eq!(retry_after(Some("-2")), Duration::from_secs(1));
    }

    #[test]
    fn a_retry_waits_only_inside_the_deadline() {
        let s = Duration::from_secs;
        assert_eq!(
            retry_budget(s(1), Duration::from_millis(200)),
            Some(TIMEOUT - s(1) - Duration::from_millis(200))
        );
        assert_eq!(retry_budget(s(13), s(1)), Some(s(1)));
        // Less than a second left for the second attempt is no retry.
        assert_eq!(retry_budget(s(13), Duration::from_millis(1500)), None);
        assert_eq!(retry_budget(s(30), s(0)), None);
        assert_eq!(retry_budget(s(15), s(0)), None);
        // A Retry-After of u64's largest is a wait like any too long for the
        // deadline, never a sum that overflows.
        assert_eq!(retry_budget(retry_after(Some("18446744073709551615")), s(1)), None);
        assert_eq!(retry_budget(Duration::MAX, Duration::ZERO), None);
    }

    fn date(year: i32, month: u8, day: u8) -> Date {
        Date::from_calendar_date(year, Month::try_from(month).expect("a real month"), day)
            .expect("a real date")
    }

    fn task(due: &str, priority: i64, content: &str) -> Task {
        let (day, time) = day_and_time(due, UtcOffset::UTC);
        Task {
            id: "1".into(),
            content: content.into(),
            priority,
            due: due.into(),
            day,
            time,
            ..Task::default()
        }
    }

    // ── the token ────────────────────────────────────────────────────────────

    #[test]
    fn a_string_token_is_trimmed() {
        let settings = serde_json::json!({ "todoistToken": "  abc123  " });
        assert_eq!(settings_token(&settings), "abc123");
    }

    #[test]
    fn a_missing_null_or_false_token_means_not_configured() {
        assert_eq!(settings_token(&serde_json::json!({})), "");
        assert_eq!(settings_token(&serde_json::json!({ "todoistToken": Value::Null })), "");
        assert_eq!(settings_token(&serde_json::json!({ "todoistToken": false })), "");
        assert_eq!(settings_token(&serde_json::json!({ "todoistToken": "" })), "");
        assert_eq!(settings_token(&serde_json::json!({ "todoistToken": "   " })), "");
        // Falsy in Python, so `str(... or "")` made it empty there too.
        assert_eq!(settings_token(&serde_json::json!({ "todoistToken": 0 })), "");
    }

    #[test]
    fn debugging_a_token_cannot_print_it() {
        let tok = Token("s3cret".into());
        assert_eq!(format!("{tok:?}"), "Token(<redacted>)");
        assert!(!format!("{tok:?}").contains("s3cret"));
        assert_eq!(tok.header(), "Bearer s3cret");
        assert_eq!(tok.len_chars(), 6);
    }

    // ── unwrapping a response ────────────────────────────────────────────────

    #[test]
    fn v1_wraps_the_list_and_v2_does_not() {
        let v1 = serde_json::json!({ "results": [{ "id": "1" }] });
        assert_eq!(task_array(&v1, &["results", "items"]).len(), 1);

        let v2 = serde_json::json!([{ "id": "1" }, { "id": "2" }]);
        assert_eq!(task_array(&v2, &["results", "items"]).len(), 2);

        let sync = serde_json::json!({ "items": [{ "id": "1" }] });
        assert_eq!(task_array(&sync, &["results", "items"]).len(), 1);
    }

    #[test]
    fn anything_else_is_no_tasks() {
        for data in [
            serde_json::json!(Value::Null),
            serde_json::json!({}),
            serde_json::json!({ "results": Value::Null }),
            serde_json::json!({ "results": "nonsense" }),
            serde_json::json!("nonsense"),
        ] {
            assert!(task_array(&data, &["results", "items"]).is_empty(), "{data}");
        }
    }

    #[test]
    fn search_reads_results_only() {
        // The Python defaulted to a bare list here rather than to the
        // document, so an `items` response is no results for search even
        // though it is results for status.
        let sync = serde_json::json!({ "items": [{ "id": "1" }] });
        assert!(task_array(&sync, &["results"]).is_empty());
    }

    // ── normalising ──────────────────────────────────────────────────────────

    #[test]
    fn only_the_fields_the_widget_renders() {
        let raw = serde_json::json!([{
            "id": "8485093748",
            "content": "Pay the water bill",
            "priority": 3,
            "due": { "date": "2026-08-29", "string": "today", "is_recurring": false },
            "url": "https://app.todoist.com/app/task/8485093748",
            "description": "ignored",
            "project_id": "ignored",
            "parent_id": "8485093700",
            "added_at": "2026-08-20T23:15:00.000000Z",
        }]);
        let tasks = normalise(task_array(&raw, &["results", "items"]), UtcOffset::UTC);
        assert_eq!(
            tasks,
            vec![Task {
                id: "8485093748".into(),
                content: "Pay the water bill".into(),
                priority: 3,
                due: "2026-08-29".into(),
                url: "https://app.todoist.com/app/task/8485093748".into(),
                day: "2026-08-29".into(),
                time: String::new(),
                recurring: false,
                project_id: "ignored".into(),
                parent_id: "8485093700".into(),
                added: "2026-08-20".into(),
                description: "ignored".into(),
                ..Task::default()
            }]
        );
    }

    #[test]
    fn a_numeric_id_becomes_a_string() {
        // The older API sent ids as numbers, which is why the Python called
        // str() on this one field.
        let raw = serde_json::json!([{ "id": 8485093748u64, "content": "x" }]);
        assert_eq!(normalise(task_array(&raw, &["results"]), UtcOffset::UTC)[0].id, "8485093748");
    }

    #[test]
    fn an_undated_task_has_an_empty_due() {
        for raw in [
            serde_json::json!([{ "id": "1", "content": "x" }]),
            serde_json::json!([{ "id": "1", "content": "x", "due": Value::Null }]),
            serde_json::json!([{ "id": "1", "content": "x", "due": "2026-08-29" }]),
            serde_json::json!([{ "id": "1", "content": "x", "due": {} }]),
        ] {
            let tasks = normalise(task_array(&raw, &["results"]), UtcOffset::UTC);
            assert_eq!(tasks[0].due, "", "{raw}");
        }
    }

    #[test]
    fn a_datetime_due_keeps_its_time() {
        // Sliced only for the sort and the overdue test; the popup renders
        // whatever came back.
        let raw = serde_json::json!([{ "due": { "date": "2026-08-29T18:30:00" } }]);
        assert_eq!(
            normalise(task_array(&raw, &["results"]), UtcOffset::UTC)[0].due,
            "2026-08-29T18:30:00"
        );
    }

    #[test]
    fn missing_null_and_zero_priorities_are_one() {
        for raw in [
            serde_json::json!([{ "id": "1" }]),
            serde_json::json!([{ "id": "1", "priority": Value::Null }]),
            serde_json::json!([{ "id": "1", "priority": 0 }]),
        ] {
            assert_eq!(
                normalise(task_array(&raw, &["results"]), UtcOffset::UTC)[0].priority,
                1,
                "{raw}"
            );
        }
        let raw = serde_json::json!([{ "id": "1", "priority": "4" }]);
        assert_eq!(normalise(task_array(&raw, &["results"]), UtcOffset::UTC)[0].priority, 4);
    }

    #[test]
    fn a_non_object_in_the_array_is_skipped() {
        let raw = serde_json::json!([{ "id": "1" }, "nonsense", 42, Value::Null, { "id": "2" }]);
        let tasks = normalise(task_array(&raw, &["results"]), UtcOffset::UTC);
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[1].id, "2");
    }

    // ── overdue ──────────────────────────────────────────────────────────────

    #[test]
    fn overdue_is_a_date_strictly_before_today() {
        let today = date(2026, 8, 29);
        assert!(is_overdue(&task("2026-08-28", 1, "x"), today));
        assert!(!is_overdue(&task("2026-08-29", 1, "x"), today));
        assert!(!is_overdue(&task("2026-08-30", 1, "x"), today));
        // A time on the due date does not make this morning's task late.
        assert!(!is_overdue(&task("2026-08-29T06:00:00", 1, "x"), today));
        assert!(is_overdue(&task("2026-08-28T23:59:00", 1, "x"), today));
    }

    #[test]
    fn an_undated_or_unparseable_task_is_not_overdue() {
        let today = date(2026, 8, 29);
        for due in ["", "nonsense", "2026-08", "2026-13-01", "2026-02-30", "-2026-08-28", "x-y-z"] {
            assert!(!is_overdue(&task(due, 1, "x"), today), "{due}");
        }
    }

    // ── sorting ──────────────────────────────────────────────────────────────

    #[test]
    fn due_date_first_priority_second_content_third() {
        let mut tasks = [
            task("2026-08-30", 4, "tomorrow, urgent"),
            task("2026-08-28", 1, "overdue, no priority"),
            task("2026-08-29", 2, "today, p3"),
            task("2026-08-29", 4, "today, p1"),
            task("2026-08-29", 4, "today, p1, later alphabetically"),
        ];
        tasks.sort_by(by_day);
        assert_eq!(
            tasks.iter().map(|t| t.content.as_str()).collect::<Vec<_>>(),
            vec![
                "overdue, no priority",
                "today, p1",
                "today, p1, later alphabetically",
                "today, p3",
                "tomorrow, urgent",
            ]
        );
    }

    #[test]
    fn undated_tasks_sort_last() {
        // "9999" beats any real date lexicographically, which is the whole
        // trick -- and it has to keep working past the year 3000.
        let mut tasks = [task("", 4, "someday"), task("2999-01-01", 1, "the far future")];
        tasks.sort_by(by_day);
        assert_eq!(tasks[0].content, "the far future");
        assert_eq!(tasks[1].content, "someday");
    }

    #[test]
    fn a_time_on_the_due_date_does_not_change_the_order() {
        // The key is the first ten characters, so an evening task does not
        // sort below tomorrow's morning one.
        let mut tasks = [
            task("2026-08-29T23:00:00", 1, "tonight"),
            task("2026-08-29T08:00:00", 1, "this morning"),
        ];
        tasks.sort_by(by_day);
        // Same day, same priority: content decides, and the times are ignored.
        assert_eq!(tasks[0].content, "this morning");
    }

    // ── the status envelope ──────────────────────────────────────────────────

    #[test]
    fn status_keys_are_in_the_order_the_python_printed_them() {
        let text = serde_json::to_string(&Status::default()).expect("a plain struct");
        assert_eq!(
            text,
            concat!(
                r#"{"configured":false,"count":0,"overdue":0,"tasks":[],"error":"","stale":false,"#,
                r#""cached_at":"","offline":false,"synced_at":"","queued":0}"#
            )
        );
    }

    #[test]
    fn task_keys_are_in_the_order_the_python_printed_them() {
        let text = serde_json::to_string(&Task::default()).expect("a plain struct");
        assert_eq!(
            text,
            concat!(
                r#"{"id":"","content":"","priority":0,"due":"","url":"","day":"","time":"","#,
                r#""recurring":false,"project_id":"","parent_id":"","added":"","description":"","#,
                r#""labels":[],"section_id":"","recurrence":"","duration":0,"deadline":"","#,
                r#""comment_count":0}"#
            )
        );
    }

    #[test]
    fn a_rejected_token_is_told_apart_from_a_bad_day() {
        // TodoistPopup.qml branches on exactly this string.
        assert_eq!(status_error(&ReqError::Http(401)), "unauthorised");
        assert_eq!(status_error(&ReqError::Http(403)), "unauthorised");
        assert_eq!(status_error(&ReqError::Http(500)), "http 500");
        assert_eq!(status_error(&ReqError::Unreachable("URLError")), "unreachable");
        assert_eq!(status_error(&ReqError::BadBody("JSONDecodeError")), "unreachable");
    }

    #[test]
    fn the_count_is_everything_due_not_everything_sent() {
        let mut tasks: Vec<Task> =
            (0..25).map(|i| task("2026-08-28", 1, &format!("task {i:02}"))).collect();
        tasks.sort_by(by_day);
        let today = date(2026, 8, 29);
        let count = tasks.len();
        let overdue = tasks.iter().filter(|t| is_overdue(t, today)).count();
        tasks.truncate(MAX_TASKS);
        assert_eq!(count, 25);
        assert_eq!(overdue, 25);
        assert_eq!(tasks.len(), 20);
    }

    // ── the day and the time ─────────────────────────────────────────────────

    fn offset(hours: i8) -> UtcOffset {
        UtcOffset::from_hms(hours, 0, 0).expect("a real offset")
    }

    #[test]
    fn a_day_is_its_own_day_with_no_time() {
        assert_eq!(day_and_time("2026-12-04", offset(10)), ("2026-12-04".into(), String::new()));
    }

    #[test]
    fn a_floating_time_is_read_as_written_wherever_the_clock_is() {
        for hours in [-5, 0, 10] {
            assert_eq!(
                day_and_time("2026-12-04T09:30:00.000000", offset(hours)),
                ("2026-12-04".into(), "09:30".into())
            );
        }
    }

    #[test]
    fn a_fixed_time_falls_on_the_day_the_clock_here_says() {
        // Half past ten at night in UTC is half past eight the next morning
        // in Sydney's winter, and still half past five that evening in
        // New York's.
        let due = "2026-07-03T22:30:00Z";
        assert_eq!(day_and_time(due, offset(10)), ("2026-07-04".into(), "08:30".into()));
        assert_eq!(day_and_time(due, offset(-5)), ("2026-07-03".into(), "17:30".into()));
        assert_eq!(
            day_and_time("2026-07-03T22:30:00.000000Z", UtcOffset::UTC),
            ("2026-07-03".into(), "22:30".into())
        );
    }

    #[test]
    fn a_fixed_time_past_the_last_day_the_clock_holds_is_read_as_written() {
        let due = "9999-12-31T23:30:00Z";
        assert_eq!(day_and_time(due, offset(10)), ("9999-12-31".into(), "23:30".into()));
        assert_eq!(day_and_time(due, offset(-5)), ("9999-12-31".into(), "18:30".into()));
    }

    #[test]
    fn a_time_that_does_not_parse_leaves_the_day() {
        for due in
            ["2026-12-04T9:30:00", "2026-12-04T25:00:00", "2026-12-04 09:30:00", "2026-12-04T"]
        {
            assert_eq!(
                day_and_time(due, offset(10)),
                ("2026-12-04".into(), String::new()),
                "{due}"
            );
        }
        assert_eq!(day_and_time("nonsense", offset(10)), (String::new(), String::new()));
    }

    #[test]
    fn a_task_says_whether_it_repeats_and_where_it_is() {
        let raw = serde_json::json!([
            { "id": "1", "project_id": "p1",
              "due": { "date": "2026-12-04", "is_recurring": true, "string": "every day" } },
            { "id": "2", "due": { "date": "2026-12-04", "is_recurring": false } },
            { "id": "3", "due": { "date": "2026-12-04", "is_recurring": "yes" } },
            { "id": "4" },
        ]);
        let tasks = normalise(task_array(&raw, &["results"]), offset(10));
        assert_eq!(
            tasks.iter().map(|t| t.recurring).collect::<Vec<_>>(),
            [true, false, false, false]
        );
        assert_eq!(tasks[0].project_id, "p1");
        assert_eq!(tasks[3].project_id, "");
    }

    #[test]
    fn a_task_says_its_parent_and_the_day_it_was_made_on_the_clock_here() {
        let raw = serde_json::json!([
            { "id": "1", "parent_id": "p9", "added_at": "2026-07-03T22:30:00.000000Z" },
            { "id": "2", "parent_id": Value::Null, "added_at": "2026-07-03T09:00:00Z" },
            { "id": "3" },
            { "id": "4", "parent_id": 77, "added_at": "nonsense" },
            { "id": "5", "added_at": Value::Null },
        ]);
        let ahead = normalise(task_array(&raw, &["results"]), offset(10));
        assert_eq!(
            ahead.iter().map(|t| t.parent_id.as_str()).collect::<Vec<_>>(),
            ["p9", "", "", "77", ""]
        );
        // Half past ten at night in UTC is the next morning ten hours ahead,
        // and still that evening five hours behind.
        assert_eq!(
            ahead.iter().map(|t| t.added.as_str()).collect::<Vec<_>>(),
            ["2026-07-04", "2026-07-03", "", "", ""]
        );
        let behind = normalise(task_array(&raw, &["results"]), offset(-5));
        assert_eq!(
            (behind[0].added.as_str(), behind[1].added.as_str()),
            ("2026-07-03", "2026-07-03")
        );
    }

    #[test]
    fn overdue_is_read_from_the_day_not_the_utc_date() {
        // Due at half past eight this morning in Sydney: the UTC date is
        // yesterday's, and the task is not late.
        let raw = serde_json::json!([{ "id": "1", "due": { "date": "2026-07-03T22:30:00Z" } }]);
        let tasks = normalise(task_array(&raw, &["results"]), offset(10));
        assert!(!is_overdue(&tasks[0], date(2026, 7, 4)));
        assert!(is_overdue(&tasks[0], date(2026, 7, 5)));
    }

    // ── views ────────────────────────────────────────────────────────────────

    #[test]
    fn upcoming_asks_for_today_and_the_next_days() {
        assert_eq!(upcoming_query(1), "today");
        assert_eq!(upcoming_query(7), "today | next 7 days");
        let mut asked = Vec::new();
        let today = date(2026, 12, 3);
        let clock = Clock { offset: UtcOffset::UTC, today, now: today.midnight().assume_utc() };
        let _ = fetch_upcoming_with(clock, 3, |path, params| {
            asked.push(format!("{path} {params:?}"));
            Ok(serde_json::json!({ "results": [] }))
        });
        assert_eq!(
            asked,
            [
                r#"/tasks/filter [("query", "today | next 3 days"), ("lang", "en"), ("limit", "200")]"#
            ]
        );
    }

    #[test]
    fn upcoming_keeps_exactly_its_window() {
        let today = date(2026, 12, 3);
        let tasks = vec![
            task("2026-12-02", 1, "yesterday"),
            task("2026-12-03", 1, "today"),
            task("2026-12-05T08:00:00", 1, "the day after tomorrow"),
            task("2026-12-09", 1, "the seventh day"),
            task("2026-12-10", 1, "the eighth day"),
            task("", 1, "no date"),
        ];
        let kept = within_days(tasks, today, 7);
        assert_eq!(
            kept.iter().map(|t| t.content.as_str()).collect::<Vec<_>>(),
            ["today", "the day after tomorrow", "the seventh day"]
        );
        assert!(within_days(vec![task("2026-12-04", 1, "x")], today, 1).is_empty());
    }

    #[test]
    fn a_project_is_asked_for_by_its_id_a_page_of_200() {
        let mut asked = Vec::new();
        let _ = fetch_project_with("6Jf8VQXxpwv56VQ7", UtcOffset::UTC, |path, params| {
            asked.push(format!("{path} {params:?}"));
            Ok(serde_json::json!({ "results": [] }))
        });
        assert_eq!(asked, [r#"/tasks [("project_id", "6Jf8VQXxpwv56VQ7"), ("limit", "200")]"#]);
    }

    #[test]
    fn a_view_counts_everything_and_lists_its_most() {
        let tasks: Vec<Task> =
            (0..60).map(|i| task("2026-12-04", 1, &format!("t{i:02}"))).collect();
        let shown = view(tasks, date(2026, 12, 3), MAX_LISTED, by_day);
        assert_eq!((shown.count, shown.overdue, shown.tasks.len()), (60, 0, 50));
        assert!(shown.configured);
    }

    #[test]
    fn projects_are_four_keys_the_inbox_marked() {
        let raw = serde_json::json!([
            { "id": "p0", "name": "Inbox", "color": "grey", "inbox_project": true, "child_order": 0 },
            { "id": "p1", "name": "Home", "color": "berry_red", "inbox_project": false },
            "nonsense",
            { "id": "p2", "name": "Old", "color": "blue", "is_inbox_project": true },
        ]);
        let projects = projects_of(task_array(&raw, &["results"]));
        assert_eq!(projects.len(), 3);
        assert_eq!(
            projects[1],
            Project {
                id: "p1".into(),
                name: "Home".into(),
                color: "berry_red".into(),
                inbox: false
            }
        );
        assert!(projects[0].inbox && projects[2].inbox);
        assert_eq!(
            serde_json::to_string(&Project::default()).expect("a plain struct"),
            r#"{"id":"","name":"","color":"","inbox":false}"#
        );
        assert_eq!(
            serde_json::to_string(&Projects::default()).expect("a plain struct"),
            concat!(
                r#"{"configured":false,"projects":[],"error":"","stale":false,"cached_at":"","#,
                r#""offline":false,"synced_at":""}"#
            )
        );
    }

    // ── matrix and calendar ──────────────────────────────────────────────────

    fn contents(tasks: &[Task]) -> Vec<&str> {
        tasks.iter().map(|t| t.content.as_str()).collect()
    }

    #[test]
    fn a_window_is_a_day_at_least_and_its_most_at_most() {
        for (asked, most, days) in [
            (7, MAX_DAYS, 7),
            (28, MAX_DAYS, 28),
            (29, MAX_DAYS, 28),
            (90, MAX_DAYS, 28),
            (1, MAX_DAYS, 1),
            (0, MAX_DAYS, 1),
            (-3, MAX_DAYS, 1),
            (i64::MIN, MAX_DAYS, 1),
            (CALENDAR_DAYS, MAX_CALENDAR_DAYS, 42),
            (92, MAX_CALENDAR_DAYS, 92),
            (93, MAX_CALENDAR_DAYS, 92),
            (i64::MAX, MAX_CALENDAR_DAYS, 92),
            (0, MAX_CALENDAR_DAYS, 1),
        ] {
            assert_eq!(window_days(asked, most), days, "{asked} of at most {most}");
        }
    }

    #[test]
    fn the_matrix_asks_for_the_window_and_p1_to_p3() {
        assert_eq!(matrix_query(7), "overdue | today | next 7 days | p1 | p2 | p3");
        assert_eq!(matrix_query(28), "overdue | today | next 28 days | p1 | p2 | p3");
        // `next 1 days` is not asked: today alone is the window, as
        // `upcoming 1`'s is.
        assert_eq!(matrix_query(1), "overdue | today | p1 | p2 | p3");
        let mut asked = Vec::new();
        let today = date(2026, 12, 3);
        let clock = Clock { offset: UtcOffset::UTC, today, now: today.midnight().assume_utc() };
        let _ = fetch_matrix_with(clock, 7, |path, params| {
            asked.push(format!("{path} {params:?}"));
            Ok(serde_json::json!({ "results": [] }))
        });
        assert_eq!(
            asked,
            [
                r#"/tasks/filter [("query", "overdue | today | next 7 days | p1 | p2 | p3"), ("lang", "en"), ("limit", "200")]"#
            ]
        );
    }

    #[test]
    fn the_calendar_asks_for_the_overdue_and_the_window() {
        assert_eq!(calendar_query(42), "overdue | today | next 42 days");
        assert_eq!(calendar_query(92), "overdue | today | next 92 days");
        assert_eq!(calendar_query(1), "overdue | today");
        let mut asked = Vec::new();
        let today = date(2026, 12, 3);
        let clock = Clock { offset: UtcOffset::UTC, today, now: today.midnight().assume_utc() };
        let _ = fetch_calendar_with(clock, 42, |path, params| {
            asked.push(format!("{path} {params:?}"));
            Ok(serde_json::json!({ "results": [] }))
        });
        assert_eq!(
            asked,
            [
                r#"/tasks/filter [("query", "overdue | today | next 42 days"), ("lang", "en"), ("limit", "200")]"#
            ]
        );
    }

    #[test]
    fn the_matrix_keeps_the_window_and_p1_to_p3_and_leaves_the_backlog() {
        let today = date(2026, 12, 3);
        let tasks = vec![
            task("2026-11-20", 1, "overdue, p4"),
            task("2026-12-03", 1, "today, p4"),
            task("2026-12-09T08:00:00", 1, "the seventh day, p4"),
            task("2026-12-10", 1, "the eighth day, p4"),
            task("", 1, "no date, p4"),
            task("nonsense", 1, "no date that reads, p4"),
            task("", 4, "no date, p1"),
            task("", 3, "no date, p2"),
            task("", 2, "no date, p3"),
            task("2027-03-01", 2, "next year, p3"),
            task("2027-03-01", 4, "next year, p1"),
        ];
        assert_eq!(
            contents(&in_matrix(tasks, today, 7)),
            [
                "overdue, p4",
                "today, p4",
                "the seventh day, p4",
                "no date, p1",
                "no date, p2",
                "no date, p3",
                "next year, p3",
                "next year, p1",
            ]
        );
        let one = in_matrix(vec![task("2026-12-04", 1, "tomorrow, p4")], today, 1);
        assert!(one.is_empty(), "a window of one day is today alone");
    }

    #[test]
    fn the_calendar_keeps_the_overdue_and_the_window_and_nothing_undated() {
        let today = date(2026, 12, 3);
        let tasks = vec![
            task("2026-11-01", 1, "overdue"),
            task("2026-12-03", 1, "today"),
            task("2026-12-05T23:59:00", 1, "the third day"),
            task("2026-12-06", 1, "the fourth day"),
            task("2026-12-06", 4, "the fourth day, p1"),
            task("", 4, "no date, p1"),
        ];
        assert_eq!(contents(&in_calendar(tasks, today, 3)), ["overdue", "today", "the third day"]);
    }

    #[test]
    fn a_window_past_the_clocks_last_day_holds_nothing() {
        let last = date(9999, 12, 31);
        assert_eq!(window_end(last, 1), None);
        assert!(!falls_before(&task("9999-12-31", 1, "x"), window_end(last, 1)));
        assert!(!falls_before(&task("", 1, "x"), window_end(date(2026, 12, 3), 7)));
        assert!(falls_before(&task("2026-12-09", 1, "x"), window_end(date(2026, 12, 3), 7)));
        assert!(!falls_before(&task("2026-12-10", 1, "x"), window_end(date(2026, 12, 3), 7)));
    }

    #[test]
    fn the_matrix_sorts_by_priority_then_day_dated_first() {
        let mut tasks = vec![
            task("2026-12-05", 1, "p4, soon"),
            task("", 4, "p1, no date"),
            task("2026-12-09", 4, "p1, later"),
            task("2026-12-01", 4, "p1, overdue, second alphabetically"),
            task("2026-12-01", 4, "p1, overdue"),
            task("2026-12-03", 3, "p2, today"),
            task("", 2, "p3, no date"),
        ];
        tasks.sort_by(by_priority);
        assert_eq!(
            contents(&tasks),
            [
                "p1, overdue",
                "p1, overdue, second alphabetically",
                "p1, later",
                "p1, no date",
                "p2, today",
                "p3, no date",
                "p4, soon",
            ]
        );
    }

    #[test]
    fn the_calendar_sorts_by_day_then_the_days_own_then_by_time() {
        let mut tasks = vec![
            task("2026-12-04T09:00:00", 1, "tomorrow at nine, p4"),
            task("2026-12-04T09:00:00", 4, "tomorrow at nine, p1"),
            task("2026-12-04T08:00:00", 1, "tomorrow at eight"),
            task("2026-12-04", 1, "tomorrow, p4"),
            task("2026-12-04", 4, "tomorrow, p1"),
            task("2026-12-03T23:00:00", 1, "tonight"),
            task("2026-12-01", 1, "overdue"),
        ];
        tasks.sort_by(by_time);
        assert_eq!(
            contents(&tasks),
            [
                "overdue",
                "tonight",
                "tomorrow, p1",
                "tomorrow, p4",
                "tomorrow at eight",
                "tomorrow at nine, p1",
                "tomorrow at nine, p4",
            ]
        );
    }

    #[test]
    fn the_matrix_and_the_calendar_list_the_whole_page() {
        assert_eq!(PAGE, MAX_PAGE.to_string());
        let tasks: Vec<Task> =
            (0..200).map(|i| task("2026-12-02", 1, &format!("t{i:03}"))).collect();
        let shown = view(tasks, date(2026, 12, 3), MAX_PAGE, by_priority);
        assert_eq!((shown.count, shown.overdue, shown.tasks.len()), (200, 200, 200));
    }

    // ── review ───────────────────────────────────────────────────────────────

    /// A page of `/tasks`: the tasks numbered `ids`, and the cursor it gives.
    fn page(ids: std::ops::Range<usize>, cursor: Option<&str>) -> Value {
        let tasks: Vec<Value> = ids
            .map(|i| serde_json::json!({ "id": format!("r{i}"), "content": format!("task {i}") }))
            .collect();
        serde_json::json!({ "results": tasks, "next_cursor": cursor })
    }

    #[test]
    fn the_review_asks_for_every_task_a_page_of_200_following_the_cursor() {
        let pages = [page(0..200, Some("c1")), page(200..400, Some("c2")), page(400..405, None)];
        let mut asked = Vec::new();
        let tasks = fetch_review_with(UtcOffset::UTC, |path, params| {
            asked.push(format!("{path} {params:?}"));
            Ok(pages[asked.len() - 1].clone())
        })
        .expect("an answer");
        assert_eq!(
            asked,
            [
                r#"/tasks [("limit", "200")]"#,
                r#"/tasks [("limit", "200"), ("cursor", "c1")]"#,
                r#"/tasks [("limit", "200"), ("cursor", "c2")]"#,
            ]
        );
        assert_eq!(
            (tasks.len(), tasks[0].id.as_str(), tasks[404].id.as_str()),
            (405, "r0", "r404")
        );
    }

    #[test]
    fn the_review_stops_where_no_cursor_is_given() {
        for last in [
            serde_json::json!({ "results": [{ "id": "1" }], "next_cursor": Value::Null }),
            serde_json::json!({ "results": [{ "id": "1" }], "next_cursor": "" }),
            serde_json::json!({ "results": [{ "id": "1" }] }),
            serde_json::json!([{ "id": "1" }]),
        ] {
            let mut asked = 0;
            let tasks = fetch_review_with(UtcOffset::UTC, |_, _| {
                asked += 1;
                Ok(last.clone())
            })
            .expect("an answer");
            assert_eq!((asked, tasks.len()), (1, 1), "{last}");
        }
    }

    #[test]
    fn the_review_holds_a_thousand_at_most_in_five_pages_at_most() {
        assert_eq!(MAX_REVIEW, 5 * MAX_PAGE);
        // A cursor on every page: five pages, and the thousand they hold.
        let mut asked = 0;
        let tasks = fetch_review_with(UtcOffset::UTC, |_, _| {
            asked += 1;
            Ok(page(asked * 200..(asked + 1) * 200, Some("more")))
        })
        .expect("an answer");
        assert_eq!((asked, tasks.len()), (5, 1000));
        // Pages that come back empty, a cursor each time, still end.
        let mut asked = 0;
        let tasks = fetch_review_with(UtcOffset::UTC, |_, _| {
            asked += 1;
            Ok(page(0..0, Some("more")))
        })
        .expect("an answer");
        assert_eq!((asked, tasks.len()), (5, 0));
        // So do short ones, holding what they gave.
        let mut asked = 0;
        let tasks = fetch_review_with(UtcOffset::UTC, |_, _| {
            asked += 1;
            Ok(page(0..150, Some("more")))
        })
        .expect("an answer");
        assert_eq!((asked, tasks.len()), (5, 750));
        // A page longer than asked for is cut to the thousand, and is the last.
        let mut asked = 0;
        let tasks = fetch_review_with(UtcOffset::UTC, |_, _| {
            asked += 1;
            Ok(page(0..1200, Some("more")))
        })
        .expect("an answer");
        assert_eq!((asked, tasks.len(), tasks[999].id.as_str()), (1, 1000, "r999"));
    }

    #[test]
    fn a_review_page_that_fails_fails_the_whole() {
        for failure in failures() {
            let mut asked = 0;
            let got = fetch_review_with(UtcOffset::UTC, |_, _| {
                asked += 1;
                if asked == 1 {
                    Ok(page(0..200, Some("c1")))
                } else {
                    Err(again(&failure))
                }
            });
            assert_eq!(asked, 2, "{failure:?}");
            assert!(got.is_err_and(|e| same_failure(&e, &failure)), "{failure:?}");
        }
    }

    #[test]
    fn the_review_lists_every_task_it_holds_by_priority_and_counts_them() {
        let tasks: Vec<Task> = (0..1000)
            .map(|i| {
                let due = if i % 2 == 0 { "2026-12-02" } else { "" };
                task(due, 1 + (i % 4) as i64, &format!("t{i:04}"))
            })
            .collect();
        let shown = view(tasks, date(2026, 12, 3), MAX_REVIEW, by_priority);
        assert_eq!((shown.count, shown.tasks.len(), shown.overdue), (1000, 1000, 500));
        assert_eq!(
            (shown.tasks[0].priority, shown.tasks[0].content.as_str(), shown.tasks[999].priority),
            (4, "t0003", 1)
        );
    }

    // ── priority ─────────────────────────────────────────────────────────────

    #[test]
    fn a_level_is_one_to_four_or_p1_to_p4_in_either_case() {
        for (text, level) in [
            ("1", 1),
            ("2", 2),
            ("3", 3),
            ("4", 4),
            ("p1", 1),
            ("p2", 2),
            ("p3", 3),
            ("p4", 4),
            ("P1", 1),
            ("P4", 4),
            (" p2 ", 2),
        ] {
            assert_eq!(priority_level(text), Some(level), "{text}");
        }
        for text in [
            "", "0", "5", "p0", "p5", "p", "pp1", "1p", "01", "+1", "-1", "p 1", "1 2", "p1 p2",
            "high", "urgent", "１", "p１", "q1", "1.0",
        ] {
            assert_eq!(priority_level(text), None, "{text}");
        }
    }

    #[test]
    fn p1_is_sent_as_the_apis_four_and_nothing_else_is_sent() {
        for (level, sent) in [(1, 4), (2, 3), (3, 2), (4, 1)] {
            assert_eq!(priority_body(level), serde_json::json!({ "priority": sent }), "p{level}");
            assert_eq!(api_priority(level), sent, "p{level}");
        }
    }

    // ── subtask and delete ───────────────────────────────────────────────────

    fn words(text: &[&str]) -> Vec<String> {
        text.iter().map(|w| w.to_string()).collect()
    }

    fn subtask(parent: &str, text: &str, due: Option<&str>) -> Subtask {
        Subtask { parent: parent.into(), text: text.into(), due: due.map(Into::into) }
    }

    #[test]
    fn subtask_reads_the_id_the_due_and_the_text_in_the_order_typed() {
        let read = |w: &[&str]| subtask_args(&words(w));
        assert_eq!(read(&["t1", "Write", "the", "intro"]), subtask("t1", "Write the intro", None));
        assert_eq!(
            read(&["t1", "--due", "tomorrow", "Write the intro"]),
            subtask("t1", "Write the intro", Some("tomorrow"))
        );
        // `next week` is two words after `--due`, or one with a space.
        assert_eq!(
            read(&["t1", "--due", "next", "week", "Write", "it"]),
            subtask("t1", "Write it", Some("next week"))
        );
        assert_eq!(read(&["t1", "--due", "Next", "WEEK", "x"]).due.as_deref(), Some("Next WEEK"));
        assert_eq!(read(&["t1", "--due", "next week", "x"]), subtask("t1", "x", Some("next week")));
        // `next` before anything else is one word, which no date reads.
        assert_eq!(
            read(&["t1", "--due", "next", "month", "x"]),
            subtask("t1", "month x", Some("next"))
        );
        assert_eq!(
            read(&["--due=2026-12-25", "t1", "Write"]),
            subtask("t1", "Write", Some("2026-12-25"))
        );
        assert_eq!(
            read(&["t1", "Write", "the", "intro", "--due", "today"]),
            subtask("t1", "Write the intro", Some("today"))
        );
        // A `--due` with nothing after it, or given twice, reads as no date.
        assert_eq!(read(&["t1", "Write", "--due"]), subtask("t1", "Write", Some("")));
        assert_eq!(read(&["t1", "--due", "today", "--due=tomorrow", "x"]).due.as_deref(), Some(""));
        assert_eq!(read(&["t1", "--due=today", "--due", "today", "x"]).due.as_deref(), Some(""));
        // Other flags, and a bare `--`, are dropped as `Args` drops them; the
        // words Quick Add would read are text.
        assert_eq!(read(&["t1", "--", "--verbose", "p1", "#Home", "@x"]).text, "p1 #Home @x");
        assert_eq!(read(&[]), Subtask::default());
        assert_eq!(read(&["t1"]), subtask("t1", "", None));
        assert_eq!(read(&["t1", "  ", " "]), subtask("t1", "", None));
        assert_eq!(read(&[" t1 ", " x "]), subtask("t1", "x", None));
    }

    #[test]
    fn the_verb_taken_out_of_argv_is_the_one_args_takes() {
        for (argv, after) in [
            (&["subtask", "t1", "x"][..], &["t1", "x"][..]),
            (&["--due=today", "subtask", "t1"][..], &["--due=today", "t1"][..]),
            (&["--", "subtask", "subtask"][..], &["--", "subtask"][..]),
            (&[][..], &[][..]),
        ] {
            let parsed =
                Args::parse("jayos-todoist".into(), argv.iter().map(std::ffi::OsString::from));
            let taken = argv.iter().find(|w| !w.starts_with("--")).copied();
            assert_eq!(parsed.command.as_deref(), taken, "{argv:?}");
            assert_eq!(after_the_verb(words(argv)), words(after), "{argv:?}");
        }
    }

    #[test]
    fn a_subtasks_day_is_today_or_what_postpone_takes_but_none() {
        let today = date(2026, 12, 3);
        assert_eq!(subtask_date("today", today), Some(today));
        assert_eq!(subtask_date(" TODAY ", today), Some(today));
        assert_eq!(subtask_date("tomorrow", today), Some(date(2026, 12, 4)));
        assert_eq!(subtask_date("next week", today), Some(date(2026, 12, 7)));
        assert_eq!(subtask_date("2026-12-25", today), Some(date(2026, 12, 25)));
        assert_eq!(subtask_date("2026-12-03", today), Some(today));
        for when in ["", "none", "None", "2026-12-02", "someday", "next", "no date", "tonight"] {
            assert_eq!(subtask_date(when, today), None, "{when}");
        }
    }

    #[test]
    fn a_subtask_is_its_text_as_typed_under_its_parent_with_a_day_only_where_given() {
        assert_eq!(
            subtask_body("t1", "p1 #Home write it tomorrow", None),
            serde_json::json!({ "content": "p1 #Home write it tomorrow", "parent_id": "t1" })
        );
        assert_eq!(
            subtask_body("t1", "x", Some(date(2026, 12, 25))),
            serde_json::json!({ "content": "x", "parent_id": "t1", "due_date": "2026-12-25" })
        );
    }

    #[test]
    fn a_subtask_is_one_post_to_tasks_and_names_the_task_it_made() {
        let body = subtask_body("t1", "x", None);
        let mut asked = Vec::new();
        let made = add_subtask_with(&body, |path, sent| {
            asked.push((path.to_string(), sent.clone()));
            Ok(serde_json::json!({ "id": "n9", "content": "x", "parent_id": "t1" }))
        });
        assert_eq!(made.expect("made"), Some("n9".to_string()));
        assert_eq!(asked, [("/tasks".to_string(), body.clone())]);
        let numbered =
            add_subtask_with(&body, |_, _| Ok(serde_json::json!({ "id": 8485093748u64 })));
        assert_eq!(numbered.expect("made"), Some("8485093748".to_string()));
        // An answer that names no id `delete` could be given is a task made
        // that cannot be named, not a failure.
        for answer in [
            Value::Null,
            serde_json::json!({}),
            serde_json::json!({ "id": "" }),
            serde_json::json!({ "id": "../x" }),
            serde_json::json!({ "id": Value::Null }),
            serde_json::json!("n9"),
        ] {
            let made = add_subtask_with(&body, |_, _| Ok(answer.clone()));
            assert_eq!(made.expect("made"), None, "{answer}");
        }
        for failure in failures() {
            let mut asked = 0;
            let got = add_subtask_with(&body, |_, _| {
                asked += 1;
                Err(again(&failure))
            });
            assert_eq!(asked, 1, "{failure:?}");
            assert!(got.is_err_and(|e| same_failure(&e, &failure)), "{failure:?}");
        }
    }

    // ── due soon ─────────────────────────────────────────────────────────────

    #[test]
    fn due_soon_asks_for_today_and_tomorrow_a_page_of_200() {
        let mut asked = Vec::new();
        let _ = fetch_due_with(UtcOffset::UTC, |path, params| {
            asked.push(format!("{path} {params:?}"));
            Ok(serde_json::json!({ "results": [] }))
        });
        assert_eq!(
            asked,
            [r#"/tasks/filter [("query", "today | tomorrow"), ("lang", "en"), ("limit", "200")]"#]
        );
    }

    #[test]
    fn only_a_task_with_a_time_has_a_moment() {
        assert_eq!(moment(&task("2026-12-03", 1, "a day"), UtcOffset::UTC), None);
        assert_eq!(moment(&task("", 1, "no date"), UtcOffset::UTC), None);
        let at = moment(&task("2026-12-03T09:30:00", 1, "a time"), offset(10)).expect("a moment");
        assert_eq!(rfc3339(at), "2026-12-03T09:30:00+10:00");
    }

    #[test]
    fn due_soon_keeps_its_window_both_ends_earliest_first() {
        let today = date(2026, 12, 3);
        let now = today.with_hms(9, 0, 0).expect("a real time").assume_utc();
        let clock = Clock { offset: UtcOffset::UTC, today, now };
        let tasks = vec![
            task("2026-12-03T09:10:00", 1, "the end of the lead"),
            task("2026-12-03T09:11:00", 4, "a minute past it"),
            task("2026-12-03T09:00:00", 1, "now"),
            task("2026-12-03T08:59:00", 4, "a minute gone"),
            task("2026-12-03", 4, "all day"),
            task("2026-12-03T09:05:00", 1, "later, less urgent"),
            task("2026-12-03T09:05:00", 4, "later, urgent"),
        ];
        let soon: Vec<String> =
            due_within(tasks, clock, 10).into_iter().map(|(_, t)| t.content).collect();
        assert_eq!(soon, ["now", "later, urgent", "later, less urgent", "the end of the lead"]);
    }

    #[test]
    fn a_fixed_time_is_due_at_its_instant_wherever_the_clock_is() {
        let today = date(2026, 12, 3);
        // 09:00 in UTC is 19:00 at +10, the clock here.
        let now = today.with_hms(19, 0, 0).expect("a real time").assume_offset(offset(10));
        let clock = Clock { offset: offset(10), today, now };
        let mut fixed = Task::default();
        let (day, time) = day_and_time("2026-12-03T09:05:00Z", offset(10));
        fixed.day = day;
        fixed.time = time;
        assert_eq!(due_within(vec![fixed], clock, 10).len(), 1);
    }

    // ── the last good answer ─────────────────────────────────────────────────

    #[test]
    fn the_cache_is_under_xdg_cache_home_where_that_is_absolute() {
        let home = Path::new("/home/someone");
        assert_eq!(
            cache_dir_from(Some("/var/cache/them".into()), home),
            PathBuf::from("/var/cache/them/jayos-todoist")
        );
        for xdg in [None, Some("".into()), Some("relative/cache".into())] {
            assert_eq!(
                cache_dir_from(xdg, home),
                PathBuf::from("/home/someone/.cache/jayos-todoist")
            );
        }
    }

    #[test]
    fn only_a_failure_that_says_nothing_of_the_tasks_serves_the_last_answer() {
        for error in [
            ReqError::Unreachable("URLError"),
            ReqError::Unreachable("TimeoutError"),
            ReqError::BadBody("IncompleteRead"),
            ReqError::BadBody("JSONDecodeError"),
        ] {
            assert!(passing(&error), "{error:?}");
        }
        for code in [429, 500, 502, 503, 504] {
            assert!(passing(&ReqError::Http(code)), "{code}");
        }
        for code in [400, 401, 403, 404, 410, 422] {
            assert!(!passing(&ReqError::Http(code)), "{code}");
        }
    }

    #[test]
    fn a_moment_is_said_to_the_second_with_its_offset() {
        let at = date(2026, 12, 3).with_hms(9, 5, 7).expect("a real time");
        assert_eq!(rfc3339(at.assume_offset(offset(10))), "2026-12-03T09:05:07+10:00");
        assert_eq!(rfc3339(at.assume_offset(UtcOffset::UTC)), "2026-12-03T09:05:07+00:00");
        let newfoundland = UtcOffset::from_hms(-3, -30, 0).expect("a real offset");
        assert_eq!(rfc3339(at.assume_offset(newfoundland)), "2026-12-03T09:05:07-03:30");
    }

    #[test]
    fn a_kept_answer_reads_back_and_an_older_one_takes_defaults() {
        let shown =
            view(vec![task("2026-12-03", 4, "file the return")], date(2026, 12, 3), 20, by_day);
        let text = serde_json::to_string(&shown).expect("a plain struct");
        let back: Status = serde_json::from_str(&text).expect("what was printed reads back");
        assert_eq!((back.count, back.tasks.len(), back.stale), (1, 1, false));
        assert_eq!(back.tasks[0].content, "file the return");
        let older: Status = serde_json::from_str(
            r#"{"configured":true,"count":2,"tasks":[{"id":"7","content":"x"}]}"#,
        )
        .expect("five keys read");
        assert_eq!((older.count, older.cached_at.as_str(), older.tasks[0].priority), (2, "", 0));
    }

    // ── reopen and postpone ──────────────────────────────────────────────────

    #[test]
    fn a_task_id_is_letters_digits_and_dashes() {
        for id in ["6X7rM8997g3RQmvh", "8485093748", "a_b-c"] {
            assert!(task_id_ok(id), "{id}");
        }
        for id in ["", "../projects", "6X7/close", "6X7?x=1", "6X7 8", "6X7#", "tâche"] {
            assert!(!task_id_ok(id), "{id}");
        }
    }

    #[test]
    fn postpone_reads_tomorrow_next_week_and_a_date() {
        // 2026-12-03 is a Thursday.
        let today = date(2026, 12, 3);
        assert_eq!(today.weekday(), Weekday::Thursday);
        assert_eq!(postpone_date("tomorrow", today), Some(date(2026, 12, 4)));
        assert_eq!(postpone_date(" Tomorrow ", today), Some(date(2026, 12, 4)));
        assert_eq!(postpone_date("next week", today), Some(date(2026, 12, 7)));
        assert_eq!(postpone_date("NEXT   week", today), Some(date(2026, 12, 7)));
        assert_eq!(postpone_date("2026-12-25", today), Some(date(2026, 12, 25)));
        // Today is a day a task can be moved to; yesterday is not.
        assert_eq!(postpone_date("2026-12-03", today), Some(today));
        for when in ["2026-12-02", "", "someday", "next month", "2026-12-32", "2026-12-25T10:00:00"]
        {
            assert_eq!(postpone_date(when, today), None, "{when}");
        }
    }

    #[test]
    fn next_week_is_the_monday_after_today_whatever_today_is() {
        for day in 7..=13 {
            let today = date(2026, 12, day);
            let monday = postpone_date("next week", today).expect("a day");
            assert_eq!(monday.weekday(), Weekday::Monday, "from {today}");
            assert!(monday > today && monday <= today + time::Duration::days(7), "from {today}");
        }
    }

    #[test]
    fn postponing_writes_the_day_and_keeps_a_floating_time() {
        let target = date(2026, 12, 4);
        let body = |task: Value| postpone_body(&task, target);
        assert_eq!(
            body(serde_json::json!({ "id": "1" })),
            Ok(serde_json::json!({ "due_date": "2026-12-04" }))
        );
        assert_eq!(
            body(serde_json::json!({ "due": { "date": "2026-12-01", "is_recurring": false } })),
            Ok(serde_json::json!({ "due_date": "2026-12-04" }))
        );
        assert_eq!(
            body(
                serde_json::json!({ "due": { "date": "2026-12-01T09:30:00", "is_recurring": false } })
            ),
            Ok(serde_json::json!({ "due_string": "2026-12-04 09:30", "due_lang": "en" }))
        );
    }

    #[test]
    fn postponing_refuses_a_repeating_task_and_a_fixed_time() {
        let target = date(2026, 12, 4);
        let repeating =
            serde_json::json!({ "due": { "date": "2026-12-01", "is_recurring": true } });
        assert!(postpone_body(&repeating, target).is_err_and(|why| why.contains("repeating")));
        let fixed = serde_json::json!({ "due": { "date": "2026-12-01T22:30:00Z", "timezone": "Europe/Madrid" } });
        assert!(postpone_body(&fixed, target).is_err_and(|why| why.contains("time zone")));
    }

    #[test]
    fn none_alone_asks_postpone_for_no_date() {
        let today = date(2026, 12, 3);
        for when in ["none", "NONE", " None "] {
            assert_eq!(postpone_target(when, today), Some(Postponed::NoDate), "{when}");
        }
        assert_eq!(postpone_target("tomorrow", today), Some(Postponed::To(date(2026, 12, 4))));
        assert_eq!(postpone_target("next week", today), Some(Postponed::To(date(2026, 12, 7))));
        assert_eq!(postpone_target("2026-12-25", today), Some(Postponed::To(date(2026, 12, 25))));
        for when in ["no date", "clear", "nothing", "none please", "no", "", "2026-12-02", "none."]
        {
            assert_eq!(postpone_target(when, today), None, "{when}");
        }
        // Not a day, so `subtask`'s `--due`, which reads days, never takes it.
        assert_eq!(postpone_date("none", today), None);
    }

    #[test]
    fn clearing_a_date_takes_it_away_finds_none_or_refuses_a_rule() {
        let cleared = Ok(Some(serde_json::json!({ "due_string": "no date", "due_lang": "en" })));
        for due in [
            serde_json::json!({ "date": "2026-12-01", "is_recurring": false }),
            serde_json::json!({ "date": "2026-12-01T09:30:00", "is_recurring": false }),
            // Fixed to a zone, which a new day refuses: taking it away needs
            // no arithmetic in that zone.
            serde_json::json!({ "date": "2026-12-01T22:30:00Z", "timezone": "Europe/Madrid" }),
        ] {
            assert_eq!(clear_body(&serde_json::json!({ "id": "1", "due": due })), cleared, "{due}");
        }
        for task in [
            serde_json::json!({ "id": "1" }),
            serde_json::json!({ "id": "1", "due": Value::Null }),
            serde_json::json!({ "id": "1", "due": "2026-12-01" }),
        ] {
            assert_eq!(clear_body(&task), Ok(None), "{task}");
        }
        let repeating =
            serde_json::json!({ "due": { "date": "2026-12-01", "is_recurring": true } });
        assert_eq!(clear_body(&repeating), Err(REPEATING));
        assert_eq!(postpone_body(&repeating, date(2026, 12, 4)), Err(REPEATING));
    }

    #[test]
    fn a_project_named_in_the_text_is_quick_adds_to_read() {
        assert!(names_a_project("buy milk #Shopping"));
        assert!(names_a_project("#Home fix the gate"));
        assert!(!names_a_project("buy milk"));
        assert!(!names_a_project("ticket # 4"));
        assert!(!names_a_project("C#"));
    }

    // ── quick add ────────────────────────────────────────────────────────────

    #[test]
    fn a_bare_task_lands_in_today() {
        assert_eq!(with_date_hint("buy milk"), "buy milk today");
        assert_eq!(
            with_date_hint("p1 #Home email the plumber"),
            "p1 #Home email the plumber today"
        );
    }

    #[test]
    fn a_task_that_already_says_when_is_left_alone() {
        for text in [
            "call Sam tomorrow",
            "standup at 9",
            "dentist on 3/12",
            "review the draft next week",
            "pay rent in 3 days",
            "book flights aug 14",
            "gym tonight",
            "TIDY THE SHED SATURDAY",
        ] {
            assert_eq!(with_date_hint(text), text, "{text}");
        }
    }

    #[test]
    fn the_hints_are_substrings_which_matches_more_than_it_means_to() {
        // "exam" contains "am" and "training" contains "in ". Both keep their
        // undated state instead of being pushed into today. Ported as it was:
        // the alternative -- word matching -- would change which tasks the
        // badge counts, and this has been the behaviour since it was written.
        assert_eq!(with_date_hint("revise for the exam"), "revise for the exam");
        assert_eq!(with_date_hint("marmalade"), "marmalade");
    }

    // ── check ────────────────────────────────────────────────────────────────

    #[test]
    fn the_check_report_never_contains_the_token() {
        let report = token_report("token file", "s3cret-token".chars().count(), None);
        assert!(report.contains("token: present (token file, 12 chars)"));
        assert!(!report.contains("s3cret"));
        // Only the settings.json source, or a file others can read, gets
        // the "chmod 600" nudge.
        assert!(!report.contains("chmod 600"));
        assert!(token_report("settings.json", 40, None).contains("chmod 600"));
    }

    #[test]
    fn a_token_file_other_accounts_can_read_is_named_with_its_fix() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("jayos-todoist-open-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a scratch directory");
        let file = dir.join("todoist-token");
        fs::write(&file, "s3cret-token\n").expect("a token file");
        for (mode, open) in [(0o644, true), (0o640, true), (0o600, false), (0o400, false)] {
            fs::set_permissions(&file, fs::Permissions::from_mode(mode)).expect("its mode");
            assert_eq!(token_file_open(&file).is_some(), open, "{mode:o}");
        }
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).expect("its mode");
        let report = token_report("token file", 12, token_file_open(&file));
        assert!(report.contains(&format!("chmod 600 {}", file.display())), "{report}");
        assert!(!report.contains("s3cret"), "{report}");
        assert_eq!(token_file_open(&dir.join("absent")), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_no_token_report_names_the_config_root_it_actually_uses() {
        let report = no_token_report(std::path::Path::new("/home/someone/.config"));
        assert!(report.starts_with("no token configured\n"));
        assert!(report.contains(
            "  then:  install -m600 /dev/null /home/someone/.config/quickshell/todoist-token"
        ));
    }

    // ── the queue ────────────────────────────────────────────────────────────

    fn close(id: &str) -> Command {
        Command::new("item_close", serde_json::json!({ "id": id }), "complete", id)
    }

    /// An answer that says `ok` of every command in `batch`, and gives each
    /// one that makes something a real id.
    fn all_ok(batch: &[Value]) -> Value {
        let mut status = serde_json::Map::new();
        let mut made = serde_json::Map::new();
        for command in batch {
            status.insert(text_of(command.get("uuid")), Value::from("ok"));
            if let Some(temp) = command.get("temp_id") {
                made.insert(
                    text_of(Some(temp)),
                    Value::from(format!("real-{}", text_of(Some(temp)))),
                );
            }
        }
        serde_json::json!({ "sync_status": status, "temp_id_mapping": made })
    }

    #[test]
    fn a_uuid_is_version_4_and_never_the_same_twice() {
        let mut seen = BTreeSet::new();
        for _ in 0..2000 {
            let uuid = new_uuid();
            let parts: Vec<&str> = uuid.split('-').collect();
            assert_eq!(
                parts.iter().map(|p| p.len()).collect::<Vec<_>>(),
                [8, 4, 4, 4, 12],
                "{uuid}"
            );
            assert!(uuid
                .bytes()
                .all(|b| b == b'-' || b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
            assert!(parts[2].starts_with('4'), "{uuid}");
            assert!("89ab".contains(&parts[3][..1]), "{uuid}");
            assert!(seen.insert(uuid));
        }
    }

    #[test]
    fn a_command_is_sent_as_todoist_reads_it_and_nothing_of_this_programs() {
        let plain = close("t1");
        let wire = plain.wire();
        assert_eq!(wire.as_object().map(|o| o.len()), Some(3));
        assert_eq!(wire["type"], "item_close");
        assert_eq!(wire["uuid"], Value::from(plain.uuid.clone()));
        assert_eq!(wire["args"], serde_json::json!({ "id": "t1" }));
        let made =
            Command::making("note_add", serde_json::json!({ "item_id": "t1" }), "comment", "t1");
        assert_eq!(made.wire()["temp_id"], Value::from(made.temp_id.clone()));
        assert_ne!(made.temp_id, made.uuid);
        // Kept, the verb and the task are kept with it, for a refusal's report.
        let kept: Command =
            serde_json::from_str(&serde_json::to_string(&made).expect("json")).expect("a command");
        assert_eq!(kept, made);
        assert_eq!(
            update_args("t1", serde_json::json!({ "priority": 4, "content": "x" })),
            serde_json::json!({ "id": "t1", "priority": 4, "content": "x" })
        );
    }

    #[test]
    fn the_queue_is_sent_in_order_a_hundred_at_a_time() {
        let mut queue: Vec<Command> = (0..250).map(|n| close(&format!("t{n}"))).collect();
        let order: Vec<String> = queue.iter().map(|c| c.uuid.clone()).collect();
        let mut sent = Vec::new();
        let replayed = replay(&mut queue, |batch| {
            sent.push(batch.iter().map(|c| text_of(c.get("uuid"))).collect::<Vec<_>>());
            Ok(all_ok(batch))
        });
        assert_eq!(sent.iter().map(Vec::len).collect::<Vec<_>>(), [100, 100, 50]);
        assert_eq!(sent.concat(), order);
        assert_eq!(replayed.done, order);
        assert!(queue.is_empty() && replayed.failure.is_none() && replayed.dropped.is_empty());
    }

    #[test]
    fn a_batch_is_held_to_half_a_mebibyte_and_never_to_none() {
        let long = "x".repeat(15000);
        let queue: Vec<Command> = (0..60)
            .map(|_| {
                Command::making(
                    "note_add",
                    serde_json::json!({ "item_id": "t1", "content": long }),
                    "comment",
                    "t1",
                )
            })
            .collect();
        let take = batch_len(&queue);
        assert!(take > 1 && take < 60, "{take}");
        let bytes: usize = queue[..take].iter().map(|c| c.wire().to_string().len()).sum();
        assert!(bytes <= BATCH_BYTES, "{bytes}");
        let huge = Command::making(
            "note_add",
            serde_json::json!({ "content": "y".repeat(BATCH_BYTES * 2) }),
            "comment",
            "t1",
        );
        assert_eq!(batch_len(&[huge]), 1);
    }

    #[test]
    fn what_todoist_did_not_answer_stays_queued_in_order_and_nothing_after_it_is_sent() {
        let mut queue: Vec<Command> = (0..3).map(|n| close(&format!("t{n}"))).collect();
        let order: Vec<String> = queue.iter().map(|c| c.uuid.clone()).collect();
        let replayed = replay(&mut queue, |batch| {
            let mut answer = all_ok(batch);
            answer["sync_status"].as_object_mut().expect("a map").remove(&order[1]);
            Ok(answer)
        });
        assert_eq!(replayed.done, [order[0].clone(), order[2].clone()]);
        assert_eq!(queue.iter().map(|c| c.uuid.clone()).collect::<Vec<_>>(), [order[1].clone()]);
        assert!(replayed.failure.is_some());
        let mut queue: Vec<Command> = (0..150).map(|n| close(&format!("t{n}"))).collect();
        let mut asked = 0;
        let replayed = replay(&mut queue, |_| {
            asked += 1;
            Ok(serde_json::json!({ "sync_token": "x" }))
        });
        assert_eq!(
            (asked, queue.len()),
            (1, 150),
            "an answer with no sync_status keeps every command"
        );
        assert!(matches!(replayed.failure, Some(ReqError::BadBody(_))));
    }

    #[test]
    fn a_refused_command_is_dropped_with_todoists_tag_and_the_rest_go_on() {
        let mut queue = vec![close("t1"), close("t2"), close("t3")];
        let refused = queue[1].uuid.clone();
        let replayed = replay(&mut queue, |batch| {
            let mut answer = all_ok(batch);
            answer["sync_status"][&refused] = serde_json::json!({
                "error_tag": "ITEM_NOT_FOUND", "error_code": 22, "error": "Task not found: t2's secret title"
            });
            Ok(answer)
        });
        assert!(queue.is_empty());
        assert_eq!(replayed.done.len(), 2);
        assert_eq!(replayed.dropped.len(), 1);
        assert_eq!(replayed.dropped[0].0.task_id, "t2");
        assert_eq!(replayed.dropped[0].1, "refused (ITEM_NOT_FOUND)");
        assert_eq!(refusal(&serde_json::json!({ "error_code": 20 })), "refused (error 20)");
        assert_eq!(refusal(&serde_json::json!({ "error_tag": "a b\"<x>\nY_1" })), "refused (Y_1)");
        assert_eq!(refusal(&Value::from("not ok")), "refused");
        assert_eq!(refusal(&serde_json::json!({})), "refused");
    }

    #[test]
    fn a_request_refused_whole_drops_its_batch_and_a_refused_token_or_no_answer_keeps_it() {
        for code in [400, 404, 410, 413] {
            let mut queue: Vec<Command> = (0..150).map(|n| close(&format!("t{n}"))).collect();
            let mut asked = 0;
            let replayed = replay(&mut queue, |batch| {
                asked += 1;
                if asked == 1 {
                    Err(ReqError::Http(code))
                } else {
                    Ok(all_ok(batch))
                }
            });
            assert_eq!(
                (asked, replayed.dropped.len(), replayed.done.len()),
                (2, 100, 50),
                "{code}"
            );
            assert!(queue.is_empty() && replayed.failure.is_none(), "{code}");
            assert_eq!(replayed.dropped[0].1, format!("http {code}"));
        }
        for failure in [
            ReqError::Http(401),
            ReqError::Http(403),
            ReqError::Http(429),
            ReqError::Http(500),
            ReqError::Http(503),
            ReqError::Unreachable("URLError"),
            ReqError::Unreachable("TimeoutError"),
            ReqError::BadBody("IncompleteRead"),
        ] {
            let mut queue: Vec<Command> = (0..150).map(|n| close(&format!("t{n}"))).collect();
            let mut asked = 0;
            let replayed = replay(&mut queue, |_| {
                asked += 1;
                Err(again(&failure))
            });
            assert_eq!((asked, queue.len()), (1, 150), "{failure:?}");
            assert!(replayed.dropped.is_empty() && replayed.done.is_empty(), "{failure:?}");
            assert!(replayed.failure.is_some_and(|f| same_failure(&f, &failure)), "{failure:?}");
        }
    }

    #[test]
    fn a_change_is_done_queued_or_refused_and_only_queued_where_it_was_kept() {
        let made = Command::making(
            "note_add",
            serde_json::json!({ "item_id": "t1", "content": "x" }),
            "comment",
            "t1",
        );
        let mut queue = vec![close("t0"), made.clone()];
        let (got, earlier) =
            settle(&mut queue, std::slice::from_ref(&made), true, |batch| Ok(all_ok(batch)));
        assert_eq!(
            got,
            Committed::Done { made: Some(format!("real-{}", made.temp_id)), earlier: 0 }
        );
        assert!(earlier.is_empty() && queue.is_empty());

        let ours = close("t1");
        let mut queue = vec![ours.clone()];
        let (got, _) = settle(&mut queue, std::slice::from_ref(&ours), true, |_| {
            Err(ReqError::Unreachable("URLError"))
        });
        assert_eq!(got, Committed::Queued);
        assert_eq!(queue, std::slice::from_ref(&ours));

        let mut queue = vec![ours.clone()];
        let (got, _) = settle(&mut queue, std::slice::from_ref(&ours), false, |_| {
            Err(ReqError::Unreachable("URLError"))
        });
        assert_eq!(got, Committed::Refused("unreachable".to_string()));
        assert!(queue.is_empty(), "a change that was never written down is not queued");

        let earlier_one = close("t0");
        let mut queue = vec![earlier_one.clone(), ours.clone()];
        let (got, _) =
            settle(&mut queue, std::slice::from_ref(&ours), true, |_| Err(ReqError::Http(401)));
        assert_eq!(got, Committed::Refused("unauthorised".to_string()));
        assert_eq!(
            queue,
            std::slice::from_ref(&earlier_one),
            "a refused token takes this change out, and keeps the rest"
        );

        let mut queue = vec![earlier_one.clone(), ours.clone()];
        let refused = earlier_one.uuid.clone();
        let (got, earlier) = settle(&mut queue, std::slice::from_ref(&ours), true, |batch| {
            let mut answer = all_ok(batch);
            answer["sync_status"][&refused] = serde_json::json!({ "error_tag": "ITEM_NOT_FOUND" });
            Ok(answer)
        });
        assert_eq!(got, Committed::Done { made: None, earlier: 1 });
        assert_eq!(earlier[0].0, earlier_one);

        let update = Command::new("item_update", serde_json::json!({ "id": "t1" }), "edit", "t1");
        let to = Command::new("item_move", serde_json::json!({ "id": "t1" }), "edit", "t1");
        let ours = [update.clone(), to.clone()];
        let mut queue = ours.to_vec();
        let (got, earlier) = settle(&mut queue, &ours, true, |batch| {
            let mut answer = all_ok(batch);
            answer["sync_status"][&to.uuid] =
                serde_json::json!({ "error_tag": "INVALID_ARGUMENT_VALUE" });
            Ok(answer)
        });
        assert_eq!(
            got,
            Committed::Refused(
                "refused (INVALID_ARGUMENT_VALUE), though 1 of its 2 changes were made".to_string()
            )
        );
        assert!(earlier.is_empty() && queue.is_empty());
    }

    // ── the copy ─────────────────────────────────────────────────────────────

    fn at(unix: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(unix).expect("a moment")
    }

    #[test]
    fn a_full_sync_replaces_the_copy_and_an_incremental_one_changes_it() {
        let mut copy = Synced::default();
        copy.items.insert("old".into(), serde_json::json!({ "id": "old" }));
        let full = serde_json::json!({
            "sync_token": "t1", "full_sync": true,
            "items": [{ "id": "a", "content": "one" }, { "id": "b", "content": "two" }, { "content": "no id" }],
            "projects": [{ "id": "p1", "name": "Home" }, { "id": "p2", "name": "Gone", "is_archived": true }],
            "notes": [{ "id": "n1", "item_id": "a" }],
        });
        merge(&mut copy, &full, at(1_800_000_000)).expect("merged");
        assert_eq!(copy.items.keys().collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(copy.projects.keys().collect::<Vec<_>>(), ["p1"]);
        assert_eq!((copy.sync_token.as_str(), copy.synced_unix), ("t1", 1_800_000_000));
        let since = serde_json::json!({
            "sync_token": "t2", "full_sync": false,
            "items": [{ "id": "a", "checked": true }, { "id": "b", "content": "changed" },
                      { "id": "c", "content": "new" }, { "id": "d", "is_deleted": true }],
            "notes": [{ "id": "n1", "is_deleted": true }],
            "sections": [{ "id": "s1", "is_archived": false, "name": "kept" }, { "id": "s2", "is_archived": true }],
        });
        merge(&mut copy, &since, at(1_800_000_060)).expect("merged");
        assert_eq!(copy.items.keys().collect::<Vec<_>>(), ["b", "c"]);
        assert_eq!(copy.items["b"]["content"], "changed");
        assert!(copy.notes.is_empty());
        assert_eq!(
            copy.projects.keys().collect::<Vec<_>>(),
            ["p1"],
            "what an increment does not name stays"
        );
        assert_eq!(copy.sections.keys().collect::<Vec<_>>(), ["s1"]);
        assert_eq!(copy.sync_token, "t2");
        let before = copy.clone();
        let no_token = serde_json::json!({ "full_sync": true, "items": [] });
        assert!(merge(&mut copy, &no_token, at(1_800_000_120)).is_err());
        assert_eq!((copy.items.len(), copy.sync_token.as_str()), (before.items.len(), "t2"));
    }

    #[test]
    fn a_resource_is_listed_in_todoists_order() {
        let mut copy = Synced::default();
        for (id, key, order, name) in [
            ("a", "", 2, "B"),
            ("b", "", 1, "Z"),
            ("c", "a1", 0, "C"),
            ("d", "a0", 0, "D"),
            ("e", "", 1, "A"),
        ] {
            let mut v = serde_json::json!({ "id": id, "child_order": order, "name": name });
            if !key.is_empty() {
                v["order_key"] = Value::from(key);
            }
            copy.projects.insert(id.into(), v);
        }
        let ids: Vec<String> =
            copy.listed(&copy.projects).iter().map(|v| text_of(v.get("id"))).collect();
        assert_eq!(ids, ["e", "b", "a", "d", "c"]);
    }

    #[test]
    fn the_queued_changes_are_made_to_the_tasks_as_todoist_will_make_them() {
        let mut repeating = task("2026-12-20", 1, "water");
        repeating.id = "r".into();
        repeating.recurring = true;
        let mut child = task("", 1, "step");
        child.id = "kid".into();
        child.parent_id = "gone".into();
        let mut gone = task("2026-12-20", 1, "gone");
        gone.id = "gone".into();
        let mut edited = task("2026-12-20T09:00:00", 1, "old");
        edited.id = "e".into();
        edited.duration = 30;
        edited.labels = vec!["x".into()];
        let tasks = vec![repeating, child, gone, edited];
        let queue = vec![
            close("r"),
            Command::new("item_delete", serde_json::json!({ "id": "gone" }), "delete", "gone"),
            Command::new(
                "item_update",
                serde_json::json!({ "id": "e", "content": "new", "description": "d", "priority": 4,
                                    "labels": ["a", "b"], "deadline": { "date": "2026-12-31" },
                                    "duration": null, "due": { "date": "2026-12-22T08:15:00" } }),
                "edit",
                "e",
            ),
            Command::new(
                "item_move",
                serde_json::json!({ "id": "e", "section_id": "s9" }),
                "edit",
                "e",
            ),
            Command::making(
                "note_add",
                serde_json::json!({ "item_id": "e", "content": "c" }),
                "comment",
                "e",
            ),
        ];
        let got = overlay(tasks.clone(), Vec::new(), &queue, UtcOffset::UTC);
        assert_eq!(got.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["r", "e"]);
        let e = &got[1];
        assert_eq!((e.content.as_str(), e.description.as_str(), e.priority), ("new", "d", 4));
        assert_eq!(e.labels, ["a", "b"]);
        assert_eq!((e.deadline.as_str(), e.duration), ("2026-12-31", 0));
        assert_eq!(
            (e.day.as_str(), e.time.as_str(), e.due.as_str()),
            ("2026-12-22", "08:15", "2026-12-22T08:15:00")
        );
        assert_eq!((e.section_id.as_str(), e.comment_count), ("s9", 1));

        let words = Command::new(
            "item_update",
            serde_json::json!({ "id": "e", "due": { "string": "every monday", "lang": "en" }, "deadline": null }),
            "edit",
            "e",
        );
        let kept = overlay(tasks.clone(), Vec::new(), &[words], UtcOffset::UTC);
        assert_eq!(
            kept[3].day, "2026-12-20",
            "words are Todoist's to read, and the date stays until a sync"
        );
        let none =
            Command::new("item_update", serde_json::json!({ "id": "e", "due": null }), "edit", "e");
        let cleared = overlay(tasks.clone(), Vec::new(), &[none], UtcOffset::UTC);
        assert_eq!(
            (cleared[3].due.as_str(), cleared[3].day.as_str(), cleared[3].time.as_str()),
            ("", "", "")
        );
        let moved = Command::new(
            "item_move",
            serde_json::json!({ "id": "e", "project_id": "p2" }),
            "edit",
            "e",
        );
        let mut sectioned = tasks.clone();
        sectioned[3].section_id = "s1".into();
        let moved = overlay(sectioned, Vec::new(), &[moved], UtcOffset::UTC);
        assert_eq!((moved[3].project_id.as_str(), moved[3].section_id.as_str()), ("p2", ""));
        assert_eq!(overlay(tasks.clone(), Vec::new(), &[], UtcOffset::UTC), tasks);
    }

    #[test]
    fn a_task_closed_or_deleted_offline_takes_every_task_under_it() {
        let under = |id: &str, parent: &str| {
            let mut task = task("2026-12-20", 1, id);
            task.id = id.into();
            task.parent_id = parent.into();
            task
        };
        let tasks = vec![
            under("great-grandchild", "grandchild"),
            under("top", ""),
            under("child", "top"),
            under("grandchild", "child"),
            under("other", ""),
            under("others", "other"),
        ];
        let delete = |id: &str| {
            Command::new("item_delete", serde_json::json!({ "id": id }), "delete", "a task")
        };
        let left = |tasks: &[Task], known: &[Task], command: Command| -> Vec<String> {
            overlay(tasks.to_vec(), known.to_vec(), &[command], UtcOffset::UTC)
                .into_iter()
                .map(|t| t.id)
                .collect()
        };
        assert_eq!(left(&tasks, &[], close("top")), ["other", "others"]);
        assert_eq!(left(&tasks, &[], delete("top")), ["other", "others"]);
        assert_eq!(
            left(&tasks, &[], delete("child")),
            ["top", "other", "others"],
            "what is above it stays"
        );
        // A view with the lowest alone, as one due today under tasks with no
        // date is: what is between is in the copy.
        assert_eq!(left(&tasks[..1], &tasks, close("top")), [""; 0]);

        // A repeating task moves on, and keeps what is under it.
        let mut repeats = tasks.clone();
        repeats[1].recurring = true;
        assert_eq!(left(&repeats, &[], close("top")).len(), 6);
        assert_eq!(left(&repeats[..1], &repeats, close("top")), ["great-grandchild"]);
        assert_eq!(left(&repeats, &[], delete("top")), ["other", "others"]);

        // One whose date was taken off first repeats no more.
        let undated =
            Command::new("item_update", serde_json::json!({ "id": "top", "due": null }), "e", "e");
        for view in [&repeats[..], &repeats[..1]] {
            let queue = [undated.clone(), close("top")];
            let left = overlay(view.to_vec(), repeats.clone(), &queue, UtcOffset::UTC);
            assert!(left.iter().all(|t| t.id.starts_with("other")), "{left:?}");
        }

        // Two that name each other, and a command with no id.
        let round = [under("a", "b"), under("b", "a"), under("c", "")];
        assert_eq!(left(&round, &[], close("a")), ["c"]);
        assert_eq!(left(&round, &[], delete("")), ["a", "b", "c"]);
    }

    #[test]
    fn a_kept_answer_goes_a_month_after_it_was_read_and_nothing_else_does() {
        let dir = env::temp_dir().join(format!("jayos-todoist-prune-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a directory");
        let now = SystemTime::now();
        let day = Duration::from_secs(24 * 60 * 60);
        for (name, age) in [
            ("comments-new.json", 29),
            ("comments-old.json", 31),
            ("filter-new.json", 29),
            ("filter-old.json", 31),
            ("queue.json", 400),
            ("synced.json", 400),
            ("status.json", 400),
            ("project-1.json", 400),
            ("comments-old.txt", 400),
        ] {
            let file = fs::File::create(dir.join(name)).expect("a file");
            file.set_modified(now - day * age).expect("its time set");
        }
        prune_answers(&dir, now);
        let mut left: Vec<String> = fs::read_dir(&dir)
            .expect("the directory")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(
            left,
            [
                "comments-new.json",
                "comments-old.txt",
                "filter-new.json",
                "project-1.json",
                "queue.json",
                "status.json",
                "synced.json"
            ]
        );
    }

    #[test]
    fn a_task_reads_its_description_labels_section_rule_duration_and_deadline() {
        let raw = serde_json::json!([
            { "id": "a", "description": "why", "labels": ["one", 2, "", null], "section_id": "s1",
              "due": { "date": "2026-12-20", "string": "every day", "is_recurring": true },
              "duration": { "amount": 90, "unit": "minute" }, "deadline": { "date": "2026-12-31", "lang": "en" } },
            { "id": "b", "due": { "date": "2026-12-20", "string": "20 Dec", "is_recurring": false },
              "duration": { "amount": "2", "unit": "day" }, "deadline": { "date": "2026-12-31T10:00:00" } },
            { "id": "c", "labels": null, "section_id": null, "duration": { "amount": 0, "unit": "minute" },
              "deadline": { "date": "soon" } },
            { "id": "d", "duration": { "amount": 5, "unit": "week" }, "deadline": null },
            { "id": "e", "duration": { "amount": i64::MAX, "unit": "day" } },
        ]);
        let tasks = normalise(raw.as_array().expect("a list"), UtcOffset::UTC);
        let a = &tasks[0];
        assert_eq!((a.description.as_str(), a.section_id.as_str()), ("why", "s1"));
        assert_eq!(a.labels, ["one", "2"]);
        assert_eq!(
            (a.recurrence.as_str(), a.duration, a.deadline.as_str()),
            ("every day", 90, "2026-12-31")
        );
        assert_eq!(
            (tasks[1].recurrence.as_str(), tasks[1].duration, tasks[1].deadline.as_str()),
            ("", 2880, "2026-12-31")
        );
        assert_eq!(
            (tasks[2].labels.len(), tasks[2].duration, tasks[2].deadline.as_str()),
            (0, 0, "")
        );
        assert_eq!((tasks[3].duration, tasks[4].duration), (0, 0));
        assert!(
            tasks.iter().all(|t| t.comment_count == 0),
            "Todoist's own count is deprecated, and not read"
        );
    }

    #[test]
    fn the_moment_a_view_was_read_is_read_back_from_its_cached_at() {
        for (hours, minutes) in [(0, 0), (10, 0), (-10, 0), (5, 30), (-3, -30)] {
            let offset = UtcOffset::from_hms(hours, minutes, 0).expect("an offset");
            let moment = at(1_800_000_007).to_offset(offset);
            assert_eq!(unix_of(&rfc3339(moment)), Some(1_800_000_007), "{offset}");
        }
        for text in [
            "",
            "2026-12-04",
            "2026-12-04T09:30:00Z",
            "2026-12-04T09:30:00+1000",
            "2026-13-04T09:30:00+10:00",
            "2026-12-04T09:30:00+1x:00",
        ] {
            assert_eq!(unix_of(text), None, "{text}");
        }
    }

    #[test]
    fn whats_gone_from_an_increment_is_deleted_completed_or_archived() {
        assert!(gone("items", &serde_json::json!({ "is_deleted": true })));
        assert!(gone("items", &serde_json::json!({ "checked": true })));
        assert!(!gone("items", &serde_json::json!({ "checked": false, "is_archived": true })));
        assert!(gone("projects", &serde_json::json!({ "is_archived": true })));
        assert!(gone("sections", &serde_json::json!({ "is_archived": true })));
        assert!(!gone("labels", &serde_json::json!({ "checked": true })));
        assert!(gone("notes", &serde_json::json!({ "is_deleted": true })));
    }

    #[test]
    fn a_querys_file_is_named_by_its_hash() {
        assert_eq!(fnv1a(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a("a"), 0xaf63_dc4c_8601_ec8c);
        assert_ne!(fnv1a("#Work"), fnv1a("#work"));
    }

    // ── edit and schedule ────────────────────────────────────────────────────

    fn fields_of(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    #[test]
    fn edit_reads_its_words_in_the_order_typed() {
        let (id, fields, stdin) = edit_words(&words(&[
            "t1",
            "--content",
            "-x",
            "--due=every monday 9am",
            "--labels",
            "a,b",
            "--stdin",
        ]))
        .expect("read");
        assert_eq!((id.as_str(), stdin), ("t1", true));
        assert_eq!(
            fields,
            fields_of(&[
                ("content", Value::from("-x")),
                ("due", Value::from("every monday 9am")),
                ("labels", Value::from("a,b")),
            ])
        );
        let (_, fields, _) = edit_words(&words(&["--content", "--priority", "t1"])).expect("read");
        assert_eq!(
            fields["content"], "--priority",
            "a field takes the word after it, whatever it is"
        );
        let (_, fields, _) = edit_words(&words(&["t1", "--description="])).expect("read");
        assert_eq!(fields["description"], "");
        for (given, why) in [
            (&["t1", "--content", "a", "--content=b"][..], "edit was given --content twice"),
            (&["t1", "--title", "x"][..], "edit does not take --title"),
            (&["t1", "--content"][..], "edit's --content needs a value"),
            (&["t1", "t2"][..], "edit takes one task id; its words go in --content, or on stdin"),
            (&["t1", "--", "x"][..], "edit does not take --"),
        ] {
            assert_eq!(edit_words(&words(given)).err().as_deref(), Some(why), "{given:?}");
        }
        assert_eq!(edit_words(&[]).expect("read").0, "");
    }

    #[test]
    fn edits_stdin_is_a_json_object_beside_the_flags() {
        let mut fields = fields_of(&[("content", Value::from("x"))]);
        stdin_fields(
            &mut fields,
            r#"{"due": null, "labels": null, "priority": 1, "description": "d\n"}"#,
        )
        .expect("read");
        assert_eq!(fields["due"], "none");
        assert_eq!(fields["labels"], "none");
        assert_eq!(fields["priority"], 1);
        for (text, why) in [
            ("[]", "edit's stdin is a JSON object of the fields to change"),
            ("", "edit's stdin is a JSON object of the fields to change"),
            (r#"{"content": "y"}"#, "edit was given content twice"),
            (r#"{"id": "t2"}"#, "edit's stdin does not take id"),
        ] {
            let mut fields = fields_of(&[("content", Value::from("x"))]);
            assert_eq!(stdin_fields(&mut fields, text).err().as_deref(), Some(why), "{text}");
        }
    }

    #[test]
    fn edits_fields_are_read_as_todoist_takes_them() {
        let plan = edit_plan(&fields_of(&[
            ("content", Value::from("  call  ")),
            ("description", Value::from("")),
            ("due", Value::from("every monday 9am")),
            ("deadline", Value::from("2026-12-31")),
            ("labels", Value::from(" a, b ,a")),
            ("priority", Value::from("P1")),
        ]))
        .expect("a plan");
        assert_eq!(
            Value::Object(plan.update),
            serde_json::json!({
                "content": "call", "description": "", "due": { "string": "every monday 9am", "lang": "en" },
                "deadline": { "date": "2026-12-31" }, "labels": ["a", "b"], "priority": 4,
            })
        );
        assert_eq!(plan.to, None);
        let none = edit_plan(&fields_of(&[
            ("due", Value::from("None")),
            ("deadline", Value::from("NONE")),
            ("labels", Value::from("none")),
        ]))
        .expect("a plan");
        assert_eq!(
            Value::Object(none.update),
            serde_json::json!({ "due": null, "deadline": null, "labels": [] })
        );
        let listed = edit_plan(&fields_of(&[
            ("labels", serde_json::json!(["a b", "c"])),
            ("priority", Value::from(2)),
        ]))
        .expect("a plan");
        assert_eq!(
            Value::Object(listed.update),
            serde_json::json!({ "labels": ["a b", "c"], "priority": 3 })
        );
        let emptied = edit_plan(&fields_of(&[("labels", serde_json::json!([]))])).expect("a plan");
        assert_eq!(
            Value::Object(emptied.update),
            serde_json::json!({ "labels": [] }),
            "an empty list is none"
        );
        for (pairs, to) in [
            (vec![("project", "p1")], Some(Place::Project("p1".into()))),
            (vec![("section", "s1")], Some(Place::Section("s1".into()))),
            (vec![("section", "none")], Some(Place::NoSection)),
            (vec![("section", "none"), ("project", "p1")], Some(Place::Project("p1".into()))),
        ] {
            let pairs: Vec<(&str, Value)> =
                pairs.iter().map(|(k, v)| (*k, Value::from(*v))).collect();
            let plan = edit_plan(&fields_of(&pairs)).expect("a plan");
            assert_eq!(plan.to, to, "{pairs:?}");
            assert!(plan.update.is_empty());
        }
        for (pairs, why) in [
            (vec![], "edit needs something to change"),
            (vec![("content", Value::from(" "))], "edit's content cannot be empty"),
            (vec![("content", Value::from(3))], "edit's content is text"),
            (
                vec![("due", Value::from(""))],
                "edit's due takes words Todoist reads as a date, or none",
            ),
            (
                vec![("due", Value::from("x".repeat(256)))],
                "edit's due takes words Todoist reads as a date, or none",
            ),
            (
                vec![("deadline", Value::from("2026-2-3"))],
                "edit's deadline takes YYYY-MM-DD, or none",
            ),
            (
                vec![("deadline", Value::from("2026-12-31T10:00"))],
                "edit's deadline takes YYYY-MM-DD, or none",
            ),
            (
                vec![("labels", Value::from("a,"))],
                "edit's labels are names split by commas, or none",
            ),
            (vec![("labels", serde_json::json!(["a", 1]))], "edit's labels are names"),
            (
                vec![("priority", Value::from("p0"))],
                "edit's priority takes 1, 2, 3 or 4, or p1 to p4, p1 the highest",
            ),
            (vec![("project", Value::from("../x"))], "edit's project takes an id"),
            (vec![("project", Value::from("none"))], "edit's project takes an id"),
            (
                vec![("project", Value::from("p1")), ("section", Value::from("s1"))],
                "edit moves a task to a project or to a section, not both",
            ),
        ] {
            assert_eq!(edit_plan(&fields_of(&pairs)).err().as_deref(), Some(why), "{pairs:?}");
        }
    }

    #[test]
    fn a_block_starts_at_a_floating_time_and_lasts_its_minutes() {
        let start = block_start("2026-12-21T09:30").expect("a start");
        assert_eq!(block_start("2026-12-21 09:30"), Some(start));
        assert_eq!(
            block_body(start, 45),
            serde_json::json!({ "due": { "date": "2026-12-21T09:30:00" }, "duration": { "amount": 45, "unit": "minute" } })
        );
        for text in [
            "",
            "2026-12-21",
            "2026-12-21T9:30",
            "2026-12-21T09:30:00",
            "2026-12-21T24:00",
            "2026-02-30T09:00",
            "21/12/2026 09:30",
            "2026-12-21T09:30Z",
        ] {
            assert_eq!(block_start(text), None, "{text}");
        }
        let mut timed = task("2026-12-21T09:30:00", 1, "write");
        timed.duration = 45;
        assert_eq!(
            unblock_body(&timed),
            Some(serde_json::json!({ "due": { "date": "2026-12-21" }, "duration": null }))
        );
        let mut day = task("2026-12-21", 1, "write");
        assert_eq!(unblock_body(&day), None);
        day.duration = 1440;
        assert_eq!(unblock_body(&day), Some(serde_json::json!({ "duration": null })));
        let timed_only = task("2026-12-21T09:30:00", 1, "write");
        assert_eq!(
            unblock_body(&timed_only),
            Some(serde_json::json!({ "due": { "date": "2026-12-21" }, "duration": null }))
        );
    }
}
