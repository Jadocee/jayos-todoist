//! Todoist, for the top bar.
//!
//!     jayos-todoist status              JSON: configured, count, overdue, tasks
//!     jayos-todoist complete <task-id>  close a task
//!     jayos-todoist search <term...>    matching tasks, as JSON
//!     jayos-todoist add <text...>       create one through Quick Add
//!     jayos-todoist check               report whether the token works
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
//! Tasks shown are those due today or overdue, which is what a badge on a top
//! bar is for -- a count of everything in the account would be a number that
//! never changes and tells you nothing.
//!
//! WHAT THE CALLERS READ
//!
//! TopBar.qml reads `configured`, `count` and `overdue` from `status`.
//! TodoistPopup.qml reads those plus `error` and `tasks`, and each task's `id`,
//! `content`, `priority`, `due` and `url`. appLauncher.qml parses `search`'s
//! array and reads `content`, `due` and `url` from each element. None of them
//! reads stdout from `complete` or `add`, which is why those two can follow the
//! house convention of an `{"ok": ...}` envelope where the Python printed
//! nothing at all.
//!
//! `status` exits zero even when it failed. That is not an oversight in the
//! port: the QML polls it on a timer and reads `error` out of the document, and
//! a non-zero exit would tell it nothing it does not already have.

use jayos_todoist::support::{cli::Args, emit, paths};
use serde::Serialize;
use serde_json::Value;
use std::env;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};
use time::{Date, Month, OffsetDateTime, UtcOffset};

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
fn retry_budget(wait: Duration, elapsed: Duration) -> Option<Duration> {
    TIMEOUT.checked_sub(elapsed + wait).filter(|left| *left >= Duration::from_secs(1))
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
#[derive(Debug, Default, Clone, PartialEq, Serialize)]
struct Task {
    id: String,
    content: String,
    priority: i64,
    due: String,
    url: String,
}

/// Tasks due today or overdue.
///
/// The filter is evaluated by Todoist, not here: it understands the account's
/// timezone and recurrence rules, which reimplementing would get subtly wrong
/// for anyone not in UTC.
fn fetch_tasks(api: &Api, tok: &Token) -> Result<Vec<Task>, ReqError> {
    fetch_tasks_with(|path, params| api.get(path, tok, params))
}

/// The one request `fetch_tasks` makes, through `get`, so that a test can
/// count it.
///
/// Every failure is returned as it came: BASE_V1 says why there is no host to
/// fall back to.
fn fetch_tasks_with(
    get: impl FnOnce(&str, &[(&str, &str)]) -> Result<Value, ReqError>,
) -> Result<Vec<Task>, ReqError> {
    // `query`, not `filter`, and `lang` alongside it.
    //
    // v1's filter endpoint takes ?query=...&lang=en. It was once written as
    // ?filter=, the v2 spelling: v1 would have rejected every request, the
    // fallback onto v2 would have masked it, and the widget
    // would have worked while never once using the endpoint it claimed to.
    let data = get("/tasks/filter", &[("query", "today | overdue"), ("lang", "en")])?;
    Ok(normalise(task_array(&data, &["results", "items"])))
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

/// Only the fields the widget renders.
fn normalise(raw: &[Value]) -> Vec<Task> {
    raw.iter()
        .filter(|t| t.is_object())
        .map(|t| Task {
            id: text_of(t.get("id")),
            content: text_of(t.get("content")),
            priority: priority_of(t.get("priority")),
            // `due` is an object for a dated task, and absent or null for an
            // undated one. The Python's `t.get("due") or {}` collapsed both to
            // no date, which is what the empty string here means.
            due: match t.get("due") {
                Some(due @ Value::Object(_)) => text_of(due.get("date")),
                _ => String::new(),
            },
            // Todoist marks overdue only by comparing dates; the API does not
            // flag it, so the filter having matched plus a date before today
            // is what identifies one -- see `is_overdue`.
            url: text_of(t.get("url")),
        })
        .collect()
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

/// Today, in the timezone the user lives in.
///
/// `date.today()` in the Python was local and this has to match: a task due
/// today becomes overdue at local midnight, and using UTC would paint an
/// evening's tasks red for everyone west of Greenwich.
fn today_local() -> Date {
    OffsetDateTime::now_utc().to_offset(local_offset()).date()
}

/// The local UTC offset, or UTC when it cannot be determined.
///
/// `current_local_offset` refuses to answer in a process with more than one
/// thread, which this is not -- the fallback is there so a future change that
/// adds one degrades to UTC instead of panicking.
fn local_offset() -> UtcOffset {
    UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC)
}

/// Whether a task's due date is before today.
fn is_overdue(task: &Task, today: Date) -> bool {
    match parse_due_date(&task.due) {
        Some(due) => due < today,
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

/// Due date first, priority second.
///
/// These were the other way round once, which buries an overdue p4 below a p1
/// due later today -- the opposite of useful. Todoist's own clients sort by
/// date. Undated tasks sort last, since "9999" is
/// after any real date.
fn sort_tasks(tasks: &mut [Task]) {
    tasks.sort_by(|a, b| {
        due_sort_key(a)
            .cmp(&due_sort_key(b))
            .then_with(|| b.priority.cmp(&a.priority))
            .then_with(|| a.content.cmp(&b.content))
    });
}

fn due_sort_key(task: &Task) -> String {
    if task.due.is_empty() {
        "9999".to_string()
    } else {
        task.due.chars().take(10).collect()
    }
}

// ── status ───────────────────────────────────────────────────────────────────

/// What TopBar.qml and TodoistPopup.qml parse. Field order as the Python
/// printed it.
#[derive(Debug, Default, Serialize)]
struct Status {
    configured: bool,
    count: usize,
    overdue: usize,
    tasks: Vec<Task>,
    error: String,
}

/// The `error` string for a failed request.
///
/// Three values, and the popup branches on the first: "unauthorised" gets
/// "the token was rejected", anything else non-empty gets "Todoist is
/// unreachable". Being offline is not a configuration problem, so it does not
/// get the "no API token" message the user cannot act on.
fn status_error(error: &ReqError) -> String {
    match error {
        ReqError::Http(401) | ReqError::Http(403) => "unauthorised".to_string(),
        ReqError::Http(code) => format!("http {code}"),
        _ => "unreachable".to_string(),
    }
}

fn cmd_status() -> ExitCode {
    let Some(tok) = token() else {
        return emit::json(&Status::default());
    };

    let mut tasks = match fetch_tasks(&Api::new(), &tok) {
        Ok(tasks) => tasks,
        Err(error) => {
            return emit::json(&Status {
                configured: true,
                error: status_error(&error),
                ..Status::default()
            })
        }
    };

    sort_tasks(&mut tasks);

    // Counted over everything the filter matched, not over the twenty that get
    // sent: the badge says how much is due, and truncating the list must not
    // quietly change the number next to the icon.
    let today = today_local();
    let count = tasks.len();
    let overdue = tasks.iter().filter(|t| is_overdue(t, today)).count();
    tasks.truncate(MAX_TASKS);

    emit::json(&Status { configured: true, count, overdue, tasks, error: String::new() })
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
fn cmd_search(term: &str) -> ExitCode {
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
            let mut tasks = normalise(task_array(&data, &["results"]));
            tasks.truncate(MAX_TASKS);
            emit::json(&tasks)
        }
        Err(_) => emit::empty_list(),
    }
}

// ── complete ─────────────────────────────────────────────────────────────────

fn cmd_complete(task_id: Option<&str>) -> ExitCode {
    let task_id = task_id.unwrap_or("").trim();
    let Some(tok) = token() else {
        return emit::failure("no token configured");
    };
    if task_id.is_empty() {
        return emit::failure("complete needs a task id");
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
fn cmd_add(text: &str) -> ExitCode {
    let text = text.trim();
    let Some(tok) = token() else {
        return emit::failure("no token configured");
    };
    if text.is_empty() {
        return emit::failure("add needs some text");
    }

    let content = with_date_hint(text);
    // No v2 fallback and no reading of the response: the Python sent this to
    // v1 and looked only at whether the request threw.
    let body = serde_json::json!({ "text": content });
    match Api::new().post("/tasks/quick", &tok, Some(&body)) {
        Ok(_) => emit::success(),
        // status_error's vocabulary, which names the problem without naming
        // the credential.
        Err(error) => emit::failure(format!("could not add the task: {}", status_error(&error))),
    }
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
fn token_report(source: &str, chars: usize) -> String {
    let mut out = format!("token: present ({source}, {chars} chars)\n");
    if source == "settings.json" {
        out.push_str(
            "  note: a token file at ~/.config/quickshell/todoist-token can be\n\
             \x20       chmod 600, but settings.json cannot be relied on to stay private\n",
        );
    }
    out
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

fn cmd_check() -> ExitCode {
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
    let source = if token_file_path().is_file() { "token file" } else { "settings.json" };
    write_text(&token_report(source, tok.len_chars()));

    // Printed as it goes rather than assembled and printed at the end: this
    // request can take fifteen seconds, and the lines above are what tell the
    // person the wait is the network rather than the token.
    match fetch_tasks(&Api::new(), &tok) {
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
            let today = today_local();
            let overdue = tasks.iter().filter(|t| is_overdue(t, today)).count();
            write_text(&format!(
                "  {} task(s) due today or overdue, {overdue} overdue\n",
                tasks.len()
            ));
            ExitCode::SUCCESS
        }
    }
}

fn main() -> ExitCode {
    let args = Args::from_env();
    match args.command_or("status") {
        "status" => cmd_status(),
        // One argument in every call site, but joined the way the Python's
        // `" ".join(args.task_id)` was, so a shell caller that forgot to quote
        // still gets the text it typed.
        "complete" => cmd_complete(args.positional(0)),
        "add" => cmd_add(&args.rest().join(" ")),
        "search" => cmd_search(&args.rest().join(" ")),
        "check" => cmd_check(),
        other => emit::unknown_command(
            &args.program,
            other,
            &["status", "complete", "check", "add", "search"],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::Month;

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

    #[test]
    fn the_fetch_asks_v1s_filter_in_v1s_spelling() {
        let mut asked = Vec::new();
        let tasks = fetch_tasks_with(|path, params| {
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
                ("lang".to_string(), "en".to_string())
            ]
        );
    }

    #[test]
    fn a_fetch_that_fails_is_asked_once_and_says_why_as_it_came() {
        for failure in failures() {
            let mut asked = 0;
            let expected = format!("{failure:?}");
            let got = fetch_tasks_with(|_, _| {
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
    #[test]
    fn the_code_names_one_todoist_host() {
        let code: String = include_str!("jayos-todoist.rs")
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        // Spelt in two halves, so that this test is not the second host.
        let old_api = concat!("rest", "/v2");
        let host = concat!("https://", "api.todoist.com");
        assert!(!code.contains(old_api), "the code names {old_api}");
        assert_eq!(code.matches(host).count(), 1, "the code names {host} more than once");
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
    }

    fn date(year: i32, month: u8, day: u8) -> Date {
        Date::from_calendar_date(year, Month::try_from(month).expect("a real month"), day)
            .expect("a real date")
    }

    fn task(due: &str, priority: i64, content: &str) -> Task {
        Task {
            id: "1".into(),
            content: content.into(),
            priority,
            due: due.into(),
            url: String::new(),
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
        }]);
        let tasks = normalise(task_array(&raw, &["results", "items"]));
        assert_eq!(
            tasks,
            vec![Task {
                id: "8485093748".into(),
                content: "Pay the water bill".into(),
                priority: 3,
                due: "2026-08-29".into(),
                url: "https://app.todoist.com/app/task/8485093748".into(),
            }]
        );
    }

    #[test]
    fn a_numeric_id_becomes_a_string() {
        // The older API sent ids as numbers, which is why the Python called
        // str() on this one field.
        let raw = serde_json::json!([{ "id": 8485093748u64, "content": "x" }]);
        assert_eq!(normalise(task_array(&raw, &["results"]))[0].id, "8485093748");
    }

    #[test]
    fn an_undated_task_has_an_empty_due() {
        for raw in [
            serde_json::json!([{ "id": "1", "content": "x" }]),
            serde_json::json!([{ "id": "1", "content": "x", "due": Value::Null }]),
            serde_json::json!([{ "id": "1", "content": "x", "due": "2026-08-29" }]),
            serde_json::json!([{ "id": "1", "content": "x", "due": {} }]),
        ] {
            let tasks = normalise(task_array(&raw, &["results"]));
            assert_eq!(tasks[0].due, "", "{raw}");
        }
    }

    #[test]
    fn a_datetime_due_keeps_its_time() {
        // Sliced only for the sort and the overdue test; the popup renders
        // whatever came back.
        let raw = serde_json::json!([{ "due": { "date": "2026-08-29T18:30:00" } }]);
        assert_eq!(normalise(task_array(&raw, &["results"]))[0].due, "2026-08-29T18:30:00");
    }

    #[test]
    fn missing_null_and_zero_priorities_are_one() {
        for raw in [
            serde_json::json!([{ "id": "1" }]),
            serde_json::json!([{ "id": "1", "priority": Value::Null }]),
            serde_json::json!([{ "id": "1", "priority": 0 }]),
        ] {
            assert_eq!(normalise(task_array(&raw, &["results"]))[0].priority, 1, "{raw}");
        }
        let raw = serde_json::json!([{ "id": "1", "priority": "4" }]);
        assert_eq!(normalise(task_array(&raw, &["results"]))[0].priority, 4);
    }

    #[test]
    fn a_non_object_in_the_array_is_skipped() {
        let raw = serde_json::json!([{ "id": "1" }, "nonsense", 42, Value::Null, { "id": "2" }]);
        let tasks = normalise(task_array(&raw, &["results"]));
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
        let mut tasks = vec![
            task("2026-08-30", 4, "tomorrow, urgent"),
            task("2026-08-28", 1, "overdue, no priority"),
            task("2026-08-29", 2, "today, p3"),
            task("2026-08-29", 4, "today, p1"),
            task("2026-08-29", 4, "today, p1, later alphabetically"),
        ];
        sort_tasks(&mut tasks);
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
        let mut tasks = vec![task("", 4, "someday"), task("2999-01-01", 1, "the far future")];
        sort_tasks(&mut tasks);
        assert_eq!(tasks[0].content, "the far future");
        assert_eq!(tasks[1].content, "someday");
    }

    #[test]
    fn a_time_on_the_due_date_does_not_change_the_order() {
        // The key is the first ten characters, so an evening task does not
        // sort below tomorrow's morning one.
        let mut tasks = vec![
            task("2026-08-29T23:00:00", 1, "tonight"),
            task("2026-08-29T08:00:00", 1, "this morning"),
        ];
        sort_tasks(&mut tasks);
        // Same day, same priority: content decides, and the times are ignored.
        assert_eq!(tasks[0].content, "this morning");
    }

    // ── the status envelope ──────────────────────────────────────────────────

    #[test]
    fn status_keys_are_in_the_order_the_python_printed_them() {
        let text = serde_json::to_string(&Status::default()).expect("a plain struct");
        assert_eq!(text, r#"{"configured":false,"count":0,"overdue":0,"tasks":[],"error":""}"#);
    }

    #[test]
    fn task_keys_are_in_the_order_the_python_printed_them() {
        let text = serde_json::to_string(&Task::default()).expect("a plain struct");
        assert_eq!(text, r#"{"id":"","content":"","priority":0,"due":"","url":""}"#);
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
        sort_tasks(&mut tasks);
        let today = date(2026, 8, 29);
        let count = tasks.len();
        let overdue = tasks.iter().filter(|t| is_overdue(t, today)).count();
        tasks.truncate(MAX_TASKS);
        assert_eq!(count, 25);
        assert_eq!(overdue, 25);
        assert_eq!(tasks.len(), 20);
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
        let report = token_report("token file", "s3cret-token".chars().count());
        assert!(report.contains("token: present (token file, 12 chars)"));
        assert!(!report.contains("s3cret"));
        // Only the settings.json source gets the "chmod 600" nudge.
        assert!(!report.contains("chmod 600"));
        assert!(token_report("settings.json", 40).contains("chmod 600"));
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
