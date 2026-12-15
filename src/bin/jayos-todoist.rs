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
//! served. Nothing of the token is in it.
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
use std::env;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};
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

    /// DELETE a path, with nothing sent and nothing read back.
    ///
    /// Todoist answers a delete with 204 and no body (its reference's
    /// *Delete Task*), so the status is the whole answer: below 400 is done,
    /// as for every request here. No body is read. `post_empty` reads and
    /// parses one only to fail where the Python's shared reader failed, and
    /// the Python never deleted, while a body Todoist did send would say
    /// nothing the status had not.
    fn delete(&self, path: &str, tok: &Token) -> Result<(), ReqError> {
        let url = self.url(path)?;
        with_retry(|remaining| {
            self.agent
                .delete(&url)
                .header("Authorization", tok.header())
                .header("User-Agent", USER_AGENT)
                .config()
                .timeout_global(Some(remaining))
                .build()
                .call()
        })
        .map(|_| ())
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

/// POST a path with no body, discarding whatever comes back.
///
/// The body is still read and parsed, because the Python's shared `request()`
/// did: a close that answered with something unparseable failed there, and
/// fails here.
fn post_empty(api: &Api, path: &str, tok: &Token) -> Result<(), ReqError> {
    read_json(&mut api.post(path, tok, None)?).map(|_| ())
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
            }
        })
        .collect()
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
#[derive(Debug, Default, Serialize, Deserialize)]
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

/// Print a view: the tasks `fetch` finds, kept under `kept_as` as the last
/// good answer; or, where Todoist could not be asked, the last good answer
/// marked stale; or why it found none.
fn print_view(
    max: usize,
    order: Order,
    clock: Clock,
    kept_as: &str,
    fetch: impl FnOnce(&Api, &Token) -> Result<Vec<Task>, ReqError>,
) -> ExitCode {
    let Some(tok) = token() else {
        return emit::json(&Status::default());
    };
    match fetch(&Api::new(), &tok) {
        Ok(tasks) => {
            let shown = view(tasks, clock.today, max, order);
            keep(kept_as, &shown, clock.now);
            emit::json(&shown)
        }
        Err(error) => {
            let reason = status_error(&error);
            match served::<Status>(kept_as, &error) {
                Some(last) => {
                    emit::json(&Status { configured: true, error: reason, stale: true, ..last })
                }
                None => {
                    emit::json(&Status { configured: true, error: reason, ..Status::default() })
                }
            }
        }
    }
}

fn cmd_status(clock: Clock) -> ExitCode {
    print_view(MAX_TASKS, by_day, clock, "status.json", |api, tok| {
        fetch_tasks(api, tok, clock.offset)
    })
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
    print_view(MAX_LISTED, by_day, clock, &format!("upcoming-{days}.json"), |api, tok| {
        fetch_upcoming_with(clock, days, |path, params| api.get(path, tok, params))
    })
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
    print_view(MAX_PAGE, by_priority, clock, &format!("matrix-{days}.json"), |api, tok| {
        fetch_matrix_with(clock, days, |path, params| api.get(path, tok, params))
    })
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
    print_view(MAX_PAGE, by_time, clock, &format!("calendar-{days}.json"), |api, tok| {
        fetch_calendar_with(clock, days, |path, params| api.get(path, tok, params))
    })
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
    print_view(MAX_REVIEW, by_priority, clock, "review.json", |api, tok| {
        fetch_review_with(clock.offset, |path, params| api.get(path, tok, params))
    })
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

/// What `projects` prints, with `stale` and `cached_at` as `Status` has
/// them.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Projects {
    configured: bool,
    projects: Vec<Project>,
    error: String,
    stale: bool,
    cached_at: String,
}

/// The account's projects, in Todoist's order, kept as `status` keeps its
/// tasks: the page's choice of a default project and the popup's list of
/// projects are still there to choose from offline.
fn cmd_projects(clock: Clock) -> ExitCode {
    let Some(tok) = token() else {
        return emit::json(&Projects::default());
    };
    match Api::new().get("/projects", &tok, &[("limit", PAGE)]) {
        Ok(data) => {
            let listed = Projects {
                configured: true,
                projects: projects_of(task_array(&data, &["results"])),
                ..Projects::default()
            };
            keep("projects.json", &listed, clock.now);
            emit::json(&listed)
        }
        Err(error) => {
            let reason = status_error(&error);
            match served::<Projects>("projects.json", &error) {
                Some(last) => {
                    emit::json(&Projects { configured: true, error: reason, stale: true, ..last })
                }
                None => {
                    emit::json(&Projects { configured: true, error: reason, ..Projects::default() })
                }
            }
        }
    }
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
    print_view(MAX_LISTED, by_day, clock, &format!("project-{project_id}.json"), |api, tok| {
        fetch_project_with(&project_id, clock.offset, |path, params| api.get(path, tok, params))
    })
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
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let dir = cache_dir();
    if make {
        let _ = fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
    }
    let meta = fs::symlink_metadata(&dir).ok()?;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let euid = unsafe { libc::geteuid() };
    if !meta.is_dir() || meta.uid() != euid {
        eprintln!(
            "jayos-todoist: {} is not a directory of this account's, so nothing is kept there",
            dir.display()
        );
        return None;
    }
    if meta.mode() & 0o077 != 0
        && fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).is_err()
    {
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

/// Write `text` to `path`, in the cache directory, 0600: beside it first and
/// renamed over it, so that a reader finds the old file or the new one and
/// never half of one.
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let beside = path.with_file_name(format!(".{name}.{}", std::process::id()));
    let written = (|| -> io::Result<()> {
        // A file left at this name by an earlier run of the same pid is ours.
        let _ = fs::remove_file(&beside);
        let mut file =
            fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&beside)?;
        file.write_all(text.as_bytes())?;
        fs::rename(&beside, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&beside);
    }
    written
}

/// The last good answer under `name`, where `error` lets it stand and there
/// is one to read.
fn served<T: DeserializeOwned>(name: &str, error: &ReqError) -> Option<T> {
    if !passing(error) {
        return None;
    }
    let text = fs::read_to_string(private_dir(false)?.join(name)).ok()?;
    serde_json::from_str(&text).ok()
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
    let failed = |error: String| Status { configured: true, error, ..Status::default() };
    match fetch_due_with(clock.offset, |path, params| api.get(path, &tok, params)) {
        Err(error) => emit::json(&failed(status_error(&error))),
        Ok(tasks) => match remind_once(due_within(tasks, clock, minutes), clock.now) {
            Some(named) => emit::json(&Status {
                configured: true,
                count: named.len(),
                tasks: named,
                ..Status::default()
            }),
            None => emit::json(&failed("no record".to_string())),
        },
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
/// Every failure is an empty array, including a rejected token. appLauncher.qml
/// shows "No matching tasks" for that, which is wrong but is what it has always
/// shown -- and the launcher has no room to explain an API error mid-keystroke.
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
        Err(_) => emit::empty_list(),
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

fn cmd_complete(task_id: Option<&str>) -> ExitCode {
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

    let api = Api::new();
    if close_task_with(task_id, |path| post_empty(&api, path, &tok)).is_ok() {
        return emit::success();
    }
    // The reason is on stderr already, from the request that failed. This
    // message stays vague on purpose: it is printed on stdout, and nothing
    // about a rejected credential belongs there.
    emit::failure("could not close the task")
}

/// The one request a close makes, through `post`, so that a test can count it.
///
/// It once tried rest/v2 after v1; BASE_V1 says why it no longer does.
fn close_task_with(
    task_id: &str,
    post: impl FnOnce(&str) -> Result<(), ReqError>,
) -> Result<(), ReqError> {
    post(&format!("/tasks/{task_id}/close"))
}

// ── reopen ───────────────────────────────────────────────────────────────────

/// Open a closed task again: what the popup's Undo runs, a few seconds after
/// a close.
///
/// Todoist puts a reopened task back with its subtasks and its section. A
/// repeating task is not closed by a close but moved to its next date, which
/// a reopen does not move back; the popup offers no Undo for one, and the
/// `recurring` key is how it knows.
fn cmd_reopen(task_id: Option<&str>) -> ExitCode {
    let task_id = task_id.unwrap_or("").trim();
    let Some(tok) = token() else {
        return emit::failure("no token configured");
    };
    if !task_id_ok(task_id) {
        return emit::failure("reopen needs a task id");
    }
    match post_empty(&Api::new(), &format!("/tasks/{task_id}/reopen"), &tok) {
        Ok(()) => emit::success(),
        Err(_) => emit::failure("could not reopen the task"),
    }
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
/// One request and no read first, unlike `postpone`: a priority is a field
/// of its own, and an update that names it alone leaves the task's date,
/// and a repeating task's rule, as they were, so no task has to be told
/// apart. The level is refused before anything is sent, as an id is.
fn cmd_priority(task_id: Option<&str>, level: &str) -> ExitCode {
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
    match Api::new().post(&format!("/tasks/{task_id}"), &tok, Some(&priority_body(level))) {
        Ok(_) => emit::success(),
        Err(error) => {
            emit::failure(format!("could not set the task's priority: {}", status_error(&error)))
        }
    }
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
fn cmd_delete(task_id: Option<&str>) -> ExitCode {
    let task_id = task_id.unwrap_or("").trim();
    let Some(tok) = token() else {
        return emit::failure("no token configured");
    };
    if !task_id_ok(task_id) {
        return emit::failure("delete needs a task id");
    }
    let api = Api::new();
    match delete_task_with(task_id, |path| api.delete(path, &tok)) {
        Ok(()) => emit::success(),
        Err(error) => emit::failure(format!("could not delete the task: {}", status_error(&error))),
    }
}

/// The one request a delete makes, through `delete`, so that a test can
/// count it.
fn delete_task_with(
    task_id: &str,
    delete: impl FnOnce(&str) -> Result<(), ReqError>,
) -> Result<(), ReqError> {
    delete(&format!("/tasks/{task_id}"))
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
        "complete" => cmd_complete(args.positional(0)),
        "add" => cmd_add(&args.rest().join(" "), args.value("project")),
        "search" => cmd_search(&args.rest().join(" "), clock),
        "check" => cmd_check(clock),
        "upcoming" => cmd_upcoming(args.positional_number(0, 7), clock),
        "project" => cmd_project(args.positional(0), clock),
        "projects" => cmd_projects(clock),
        "reopen" => cmd_reopen(args.positional(0)),
        // The words after the id, joined, so that `postpone <id> next week`
        // reads as it is typed.
        "postpone" => cmd_postpone(args.positional(0), &after_the_id(&args), clock),
        "due-soon" => cmd_due_soon(args.positional_number(0, 10), clock),
        "matrix" => cmd_matrix(args.positional_number(0, 7), clock),
        "calendar" => cmd_calendar(args.positional_number(0, CALENDAR_DAYS), clock),
        // Joined as postpone's are, so that a level with a word after it is
        // no level and is refused, rather than set with the word dropped.
        "priority" => cmd_priority(args.positional(0), &after_the_id(&args)),
        "review" => cmd_review(clock),
        // From argv as typed, not from `args`: `subtask_args` says why.
        "subtask" => cmd_subtask(&subtask_args(&after_the_verb(cli::argv_lossy())), clock),
        "delete" => cmd_delete(args.positional(0)),
        other => emit::unknown_command(
            &args.program,
            other,
            &[
                "status", "complete", "check", "add", "search", "upcoming", "project", "projects",
                "reopen", "postpone", "due-soon", "matrix", "calendar", "priority", "review",
                "subtask", "delete",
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
    fn a_close_that_fails_is_asked_once() {
        for failure in failures() {
            let mut asked = Vec::new();
            let expected = format!("{failure:?}");
            let got = close_task_with("6X7rM8997g3RQmvh", |path| {
                asked.push(path.to_string());
                Err(match &failure {
                    ReqError::Http(c) => ReqError::Http(*c),
                    ReqError::Unreachable(k) => ReqError::Unreachable(k),
                    ReqError::BadBody(k) => ReqError::BadBody(k),
                })
            });
            assert_eq!(asked, vec!["/tasks/6X7rM8997g3RQmvh/close".to_string()], "{expected}");
            assert!(got.is_err(), "{expected} closed the task");
        }
    }

    /// The seams above count what `fetch_tasks_with` and `close_task_with` ask,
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
            r#"{"configured":false,"count":0,"overdue":0,"tasks":[],"error":"","stale":false,"cached_at":""}"#
        );
    }

    #[test]
    fn task_keys_are_in_the_order_the_python_printed_them() {
        let text = serde_json::to_string(&Task::default()).expect("a plain struct");
        assert_eq!(
            text,
            r#"{"id":"","content":"","priority":0,"due":"","url":"","day":"","time":"","recurring":false,"project_id":"","parent_id":"","added":""}"#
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
            r#"{"configured":false,"projects":[],"error":"","stale":false,"cached_at":""}"#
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

    #[test]
    fn a_delete_is_one_request_for_the_task_and_a_failure_is_asked_once() {
        let mut asked = Vec::new();
        let got = delete_task_with("6X7rM8997g3RQmvh", |path| {
            asked.push(path.to_string());
            Ok(())
        });
        assert!(got.is_ok());
        assert_eq!(asked, ["/tasks/6X7rM8997g3RQmvh"]);
        for failure in failures() {
            let mut asked = 0;
            let got = delete_task_with("6X7rM8997g3RQmvh", |_| {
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
}
