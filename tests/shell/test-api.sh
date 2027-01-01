#!/usr/bin/env bash
#
# Every verb, through real HTTP, against a stand-in Todoist on this machine.
#
#   tests/shell/test-api.sh
#
# Runs the program in JAYOS_TODOIST_BIN_DIR, or target/release, or
# target/debug, the first that holds it, as tests/shell/test-cli.sh does.
#
# WHY A STAND-IN, AND WHAT IT CANNOT SAY
#
# `cargo test` holds the functions, and test-cli.sh the shapes the program
# prints with no token. Neither sends a request, so neither can see what the
# program asks Todoist, which header the token goes in, what a 401, a 500 or
# a body cut short turns into on stdout, or whether a 429 is waited on. This
# runs the binary with JAYOS_TODOIST_API pointed at tests/shell/lib/
# stand-in-todoist.py, which answers from a scenario each case writes and
# records every request, so each case checks both sides: what the program
# printed, and what it sent.
#
# What the stand-in answers is Todoist's API reference read, not Todoist run:
# a case passing here says the program does what the reference says Todoist
# expects, and no more.
#
# Every case runs with a home, a config root, a cache and a settings file of
# its own, with TZ=UTC so that "today" is the day `date -u` names, and with
# nothing else of the environment: no proxy, and no token of the machine's.
# The cache outlives a case, as it outlives a run on a machine: a case that
# needs none says `forget` first.

set -uo pipefail

SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
if [[ -n "${JAYOS_TODOIST_BIN_DIR:-}" ]]; then
    DIR=$JAYOS_TODOIST_BIN_DIR
elif [[ -x "$SRC/target/release/jayos-todoist" ]]; then
    DIR="$SRC/target/release"
else
    DIR="$SRC/target/debug"
fi
BIN="$DIR/jayos-todoist"
STANDIN="$SRC/tests/shell/lib/stand-in-todoist.py"

if [[ ! -x "$BIN" ]]; then
    echo "  no jayos-todoist in $DIR: run cargo build, or set JAYOS_TODOIST_BIN_DIR" >&2
    exit 2
fi
for tool in jq python3; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        # Both are in the recipes' checkdepends. Every case reads JSON, and
        # every case needs the stand-in, so with either missing none can run.
        echo "  test-api not exercised: $tool is not installed" >&2
        exit 2
    fi
done

PASS=0
FAIL=0
SKIP=0
SERVER=""
WORK="$(mktemp -d "${TMPDIR:-/tmp}/jayos-todoist-api.XXXXXX")" || exit 2
cleanup() {
    [[ -n "$SERVER" ]] && kill "$SERVER" 2>/dev/null
    rm -rf "${WORK:?}"
}
trap cleanup EXIT

pass() { PASS=$((PASS + 1)); printf '  \033[32mok\033[0m   %s\n' "$1"; }
bad()  { FAIL=$((FAIL + 1)); printf '  \033[31mfail\033[0m %s\n' "$1"; }
skip() { printf '  skip %s\n' "$1"; SKIP=$((SKIP + 1)); }
check() { # check <what> <expected> <actual>
    if [[ "$2" == "$3" ]]; then pass "$1"; else
        bad "$1"; printf '         expected: %s\n' "$2"; printf '         actual:   %s\n' "$3"; fi
}

mkdir -p "$WORK/home" "$WORK/config/quickshell" "$WORK/cache" "$WORK/runtime"
SETTINGS="$WORK/config/quickshell/settings.json"
TOKEN_FILE="$WORK/config/quickshell/todoist-token"
# Long and unlike anything else in a case, so that finding it anywhere it
# should not be is a grep, not a judgment.
TOKEN="stand-in-token-7c1f9e04b2a85d36"
# Made as the README makes it, so that later writes into it keep its mode.
install -m600 /dev/null "$TOKEN_FILE"
printf '%s\n' "$TOKEN" > "$TOKEN_FILE"
printf '{}\n' > "$SETTINGS"
printf '{}\n' > "$WORK/scenario.json"

python3 -I "$STANDIN" "$WORK/scenario.json" "$WORK/requests.jsonl" "$WORK/port" 2>"$WORK/server.err" &
SERVER=$!
for _ in $(seq 100); do
    [[ -s "$WORK/port" ]] && break
    sleep 0.1
done
if [[ ! -s "$WORK/port" ]]; then
    echo "  test-api not exercised: the stand-in did not start: $(head -c 300 "$WORK/server.err")" >&2
    exit 2
fi
PORT=$(cat "$WORK/port")
API="http://127.0.0.1:$PORT/api/v1"

TODAY=$(date -u +%F)
YESTERDAY=$(date -u -d yesterday +%F)
TOMORROW=$(date -u -d tomorrow +%F)

# A case's scenario, with a counter in it, so that two cases with the same
# answers still read as a change and the stand-in starts their turns afresh.
CASE=0
scenario() { # scenario <json>
    CASE=$((CASE + 1))
    jq -c --argjson n "$CASE" '. + {"#case": $n}' <<<"$1" > "$WORK/scenario.next" \
        && mv "$WORK/scenario.next" "$WORK/scenario.json"
}

EXTRA=()
# From inside WORK, so that a relative path the program wrongly took lands
# there, where a case can look for it, and never in the checkout.
run() { # run <args...>: stdout to $WORK/out, stderr to $WORK/err, the status echoed
    : > "$WORK/requests.jsonl"
    (cd "$WORK" && env -i PATH="$PATH" HOME="$WORK/home" XDG_CONFIG_HOME="$WORK/config" \
        XDG_CACHE_HOME="$WORK/cache" XDG_RUNTIME_DIR="$WORK/runtime" QS_SETTINGS="$SETTINGS" \
        TZ=UTC JAYOS_TODOIST_API="$API" ${EXTRA[@]+"${EXTRA[@]}"} \
        "$BIN" "$@" >"$WORK/out" 2>"$WORK/err")
    echo $?
}
asked() { jq -s 'length' "$WORK/requests.jsonl"; }
first() { jq -r -s ".[0]$1" "$WORK/requests.jsonl"; }
out() { jq -r "$1" "$WORK/out" 2>/dev/null || echo "(not JSON: $(head -c 200 "$WORK/out"))"; }
# Whether the token reached stdout, stderr, or any request's path or query.
leaked() {
    local where=""
    grep -qF "$TOKEN" "$WORK/out" && where+=" stdout"
    grep -qF "$TOKEN" "$WORK/err" && where+=" stderr"
    jq -e -s --arg t "$TOKEN" 'any(.[]; (.path + (.query | tostring)) | contains($t))' \
        "$WORK/requests.jsonl" >/dev/null && where+=" a URL"
    echo "${where:- nowhere}"
}
KEPT="$WORK/cache/jayos-todoist"
forget() { rm -rf "${KEPT:?}"; }

task() { # task <id> <content> <priority> <due date, or "">
    if [[ -z "$4" ]]; then
        jq -nc --arg id "$1" --arg c "$2" --argjson p "$3" \
            '{id: $id, content: $c, priority: $p, due: null, url: ("https://app.todoist.com/app/task/" + $id)}'
    else
        jq -nc --arg id "$1" --arg c "$2" --argjson p "$3" --arg d "$4" \
            '{id: $id, content: $c, priority: $p, url: ("https://app.todoist.com/app/task/" + $id),
              due: {date: $d, string: $d, lang: "en", is_recurring: false, timezone: null}}'
    fi
}
THREE=$(jq -nc --argjson a "$(task t1 'call the bank' 1 "$TODAY")" \
    --argjson b "$(task t2 'pay the water bill' 4 "$TODAY")" \
    --argjson c "$(task t3 'return the library books' 1 "$YESTERDAY")" '[$a, $b, $c]')
answer() { # answer <route> <status> <body json> -- one route, one answer
    jq -nc --arg r "$1" --argjson s "$2" --argjson b "$3" '{($r): [{status: $s, body: $b}]}'
}

echo
echo "status: what it asks, and what it makes of the answer"
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $THREE, \"next_cursor\": null}")"
ST=$(run status)
check "status succeeds over three tasks" "0|true|3|1|" \
    "$ST|$(out .configured)|$(out .count)|$(out .overdue)|$(out .error)"
check "overdue first, then today's by priority, highest first" "t3 t2 t1" "$(out '[.tasks[].id] | join(" ")')"
check "a task is the Python's five keys, then the day, the time, whether it repeats, its project, its parent and the day it was made" \
    "id,content,priority,due,url,day,time,recurring,project_id,parent_id,added,description,labels,section_id,recurrence,duration,deadline,comment_count|$YESTERDAY|https://app.todoist.com/app/task/t3" \
    "$(out '.tasks[0] | keys_unsorted | join(",")')|$(out '.tasks[0].due')|$(out '.tasks[0].url')"
check "one request, to the filter" "1|GET|/api/v1/tasks/filter" "$(asked)|$(first .method)|$(first .path)"
check "asking today | overdue, in English, a page of 200" "today | overdue|en|200" \
    "$(first '.query.query[0]')|$(first '.query.lang[0]')|$(first '.query.limit[0]')"
check "the token in the Authorization header as a bearer" "Bearer $TOKEN" "$(first '.headers.authorization')"
check "under the name Todoist has always seen" "quickshell-todoist/1.0" "$(first '.headers["user-agent"]')"
check "and the token nowhere else" " nowhere" "$(leaked)"

# A day, a floating time and a fixed one, and one that repeats, read on a
# clock ten hours ahead of UTC, where "today" is that clock's date.
AHEAD_TODAY=$(TZ=XXX-10 date +%F)
AHEAD_YESTERDAY=$(TZ=XXX-10 date -d yesterday +%F)
TIMED=$(jq -nc --arg t "$AHEAD_TODAY" --arg y "$AHEAD_YESTERDAY" '[
    {id: "a", content: "floating", priority: 1, project_id: "p1",
     due: {date: ($t + "T09:30:00"), is_recurring: false, timezone: null}},
    {id: "b", content: "fixed", priority: 1,
     due: {date: ($y + "T22:30:00Z"), is_recurring: false, timezone: "Australia/Sydney"}},
    {id: "c", content: "every day", priority: 1,
     due: {date: $t, string: "every day", is_recurring: true}}]')
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $TIMED}")"
EXTRA=(TZ=XXX-10)
ST=$(run status)
EXTRA=()
check "a floating time keeps its day and its time" "$AHEAD_TODAY|09:30|p1" \
    "$(out '.tasks[] | select(.id == "a") | .day')|$(out '.tasks[] | select(.id == "a") | .time')|$(out '.tasks[] | select(.id == "a") | .project_id')"
check "a fixed one falls on the day ten hours ahead of UTC says, not overdue" "$AHEAD_TODAY|08:30|0" \
    "$(out '.tasks[] | select(.id == "b") | .day')|$(out '.tasks[] | select(.id == "b") | .time')|$(out .overdue)"
check "and one that repeats says so, with no time" "true||false" \
    "$(out '.tasks[] | select(.id == "c") | .recurring')|$(out '.tasks[] | select(.id == "c") | .time')|$(out '.tasks[] | select(.id == "a") | .recurring')"
# A time fixed at the last moments of 9999: ten hours ahead it falls in a
# year the clock library cannot hold, where moving it panicked and the run
# ended with nothing printed. Read as written instead, beside the others.
LAST=$(jq -nc --argjson t "$TIMED" '$t + [{id: "z", content: "the end", priority: 1,
    due: {date: "9999-12-31T23:30:00Z", is_recurring: false, timezone: "Australia/Sydney"}}]')
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $LAST}")"
EXTRA=(TZ=XXX-10)
ST=$(run status)
EXTRA=()
check "a time fixed past the last day the clock holds is read as written, and the rest still list" \
    "0|9999-12-31|23:30|4" "$ST|$(out '.tasks[] | select(.id == "z") | .day')|$(out '.tasks[] | select(.id == "z") | .time')|$(out .count)"
# Through a host name, which ureq looks up on a thread of its own: the clock
# is read before the request, so the thread cannot be alive when it is. A
# pass here does not prove the order -- the thread is usually gone by the
# time the answer is read -- and the unit test that reads main() is what
# holds it; this holds that the name's path reads the same clock.
API_SAVED=$API
API="http://localhost:$PORT/api/v1"
EXTRA=(TZ=XXX-10)
ST=$(run status)
EXTRA=()
API=$API_SAVED
check "the same, through localhost's name" "$AHEAD_TODAY|08:30|0" \
    "$(out '.tasks[] | select(.id == "b") | .day')|$(out '.tasks[] | select(.id == "b") | .time')|$(out .overdue)"

echo
echo "status: each way a request fails"
for c in "401|unauthorised" "403|unauthorised" "500|http 500" "404|http 404"; do
    code=${c%%|*}
    scenario "$(answer 'GET /api/v1/tasks/filter' "$code" '{"error": "no"}')"
    forget
    ST=$(run status)
    check "a $code is \"${c#*|}\", configured, with no tasks, and exits 0" "0|true|${c#*|}|0|0" \
        "$ST|$(out .configured)|$(out .error)|$(out .count)|$(out '.tasks | length')"
    check "  and leaves the token out of what it says" " nowhere" "$(leaked)"
done
scenario '{"GET /api/v1/tasks/filter": [{"status": 200, "raw": "<html>a captive portal</html>"}]}'
ST=$(run status)
check "a body that is not JSON is unreachable" "0|unreachable" "$ST|$(out .error)"
scenario '{"GET /api/v1/tasks/filter": [{"close": true}]}'
ST=$(run status)
check "a connection closed with no answer is unreachable" "0|unreachable" "$ST|$(out .error)"
scenario "{\"GET /api/v1/tasks/filter\": [{\"status\": 200, \"short\": true, \"body\": {\"results\": $THREE}}]}"
ST=$(run status)
check "a body cut short is unreachable" "0|unreachable" "$ST|$(out .error)"
check "  and stdout is still one document" "1" "$(jq -s length "$WORK/out" 2>/dev/null || echo none)"

echo
echo "the token: where it is read from"
scenario "$(answer 'GET /api/v1/tasks/filter' 200 '{"results": []}')"
printf '{"todoistToken": "settings-token-0a1b"}\n' > "$SETTINGS"
run status >/dev/null
check "the token file wins over the settings" "Bearer $TOKEN" "$(first '.headers.authorization')"
printf '' > "$TOKEN_FILE"
run status >/dev/null
check "an empty token file gives way to the settings" "Bearer settings-token-0a1b" "$(first '.headers.authorization')"
printf 'override-token-9f8e\n' > "$WORK/elsewhere"
EXTRA=(QS_TODOIST_TOKEN_FILE="$WORK/elsewhere")
run status >/dev/null
check "QS_TODOIST_TOKEN_FILE names the file read" "Bearer override-token-9f8e" "$(first '.headers.authorization')"
EXTRA=()
printf '%s\n' "$TOKEN" > "$TOKEN_FILE"
printf '{}\n' > "$SETTINGS"

echo
echo "search"
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $THREE}")"
ST=$(run search the bills)
check "search asks Todoist's search: filter with the words as typed" "0|search: the bills|en" \
    "$ST|$(first '.query.query[0]')|$(first '.query.lang[0]')"
check "and prints the results as a list, in Todoist's order" "t1 t2 t3" "$(out '[.[].id] | join(" ")')"
MANY=$(jq -nc '[range(25) | {id: ("m\(.)"), content: "milk \(.)", priority: 1, due: null, url: ""}]')
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $MANY}")"
run search milk >/dev/null
check "twenty of twenty-five" "20" "$(out length)"
scenario "$(answer 'GET /api/v1/tasks/filter' 500 '{}')"
ST=$(run search milk)
check "a failure is no list but why, in status's shape, and success" "0|object|true|0|http 500" \
    "$ST|$(out type)|$(out .configured)|$(out '.tasks | length')|$(out .error)"
scenario "$(answer 'GET /api/v1/tasks/filter' 401 '{}')"
ST=$(run search milk)
check "  and a token Todoist refuses is said as any view says it" "0|unauthorised" "$ST|$(out .error)"

echo
echo "upcoming: the next days, each task with its day"
WEEK=$(jq -nc --argjson y "$(task u0 'last week' 4 "$YESTERDAY")" \
    --argjson a "$(task u1 'today' 1 "$TODAY")" \
    --argjson b "$(task u2 'in three days' 2 "$(date -u -d '+3 days' +%F)")" \
    --argjson c "$(task u3 'in six days' 1 "$(date -u -d '+6 days' +%F)")" \
    --argjson d "$(task u4 'in seven days' 1 "$(date -u -d '+7 days' +%F)")" \
    --argjson e "$(task u5 'no date' 1 "")" \
    --argjson f "$(task u6 'tomorrow, urgent' 4 "$TOMORROW")" '[$y, $a, $b, $c, $d, $e, $f]')
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $WEEK}")"
ST=$(run upcoming)
check "with no number it is seven days, today among them, a page of 200" "0|1|today | next 7 days|en|200" \
    "$ST|$(asked)|$(first '.query.query[0]')|$(first '.query.lang[0]')|$(first '.query.limit[0]')"
check "keeping today to the sixth day after it, by day: the overdue, the undated and the eighth day left out" \
    "u1 u6 u2 u3|4|0" "$(out '[.tasks[].id] | join(" ")')|$(out .count)|$(out .overdue)"
check "each with the day it falls on" "$TODAY $TOMORROW" "$(out '[.tasks[0:2][].day] | join(" ")')"
check "in status's shape" "configured,count,overdue,tasks,error,stale,cached_at,offline,synced_at,queued" "$(out 'keys_unsorted | join(",")')"
run upcoming 3 >/dev/null
check "upcoming 3 asks for three days, and keeps them" "today | next 3 days|u1 u6" \
    "$(first '.query.query[0]')|$(out '[.tasks[].id] | join(" ")')"
run upcoming 1 >/dev/null
check "upcoming 1 is today" "today|u1" "$(first '.query.query[0]')|$(out '[.tasks[].id] | join(" ")')"
run upcoming 90 >/dev/null
check "a number past four weeks is four weeks" "today | next 28 days" "$(first '.query.query[0]')"
run upcoming soon >/dev/null
check "and one that is not a number is seven days" "today | next 7 days" "$(first '.query.query[0]')"
scenario "$(answer 'GET /api/v1/tasks/filter' 401 '{}')"
ST=$(run upcoming)
check "a rejected token is unauthorised, as status says it" "0|true|unauthorised|0" \
    "$ST|$(out .configured)|$(out .error)|$(out '.tasks | length')"

echo
echo "project and projects"
PROJECTS='{"results": [
    {"id": "p0", "name": "Inbox", "color": "charcoal", "inbox_project": true, "child_order": 0, "is_archived": false},
    {"id": "p1", "name": "Home", "color": "berry_red", "inbox_project": false, "child_order": 1, "is_archived": false}],
  "next_cursor": null}'
scenario "$(answer 'GET /api/v1/projects' 200 "$PROJECTS")"
ST=$(run projects)
check "projects asks for the account's projects, a page of 200" "0|1|GET|/api/v1/projects|200" \
    "$ST|$(asked)|$(first .method)|$(first .path)|$(first '.query.limit[0]')"
check "and prints each as four keys, in Todoist's order, the Inbox marked" \
    "true||p0,Inbox,charcoal,true|p1,Home,berry_red,false" \
    "$(out .configured)|$(out .error)|$(out '[.projects[] | [.id, .name, .color, (.inbox | tostring)] | join(",")] | join("|")')"
check "  four and no more" "id,name,color,inbox" "$(out '.projects[0] | keys_unsorted | join(",")')"
scenario "$(answer 'GET /api/v1/projects' 500 '{}')"
forget
ST=$(run projects)
check "a failure says why, with no projects" "0|true|http 500|0" \
    "$ST|$(out .configured)|$(out .error)|$(out '.projects | length')"
HOME_TASKS=$(jq -nc --argjson a "$(task h1 'fix the gate' 1 "")" \
    --argjson b "$(task h2 'mow' 1 "$YESTERDAY")" '[$a, $b]')
scenario "$(answer 'GET /api/v1/tasks' 200 "{\"results\": $HOME_TASKS}")"
ST=$(run project p1)
check "project asks for the tasks of that project, a page of 200" "0|1|/api/v1/tasks|p1|200" \
    "$ST|$(asked)|$(first .path)|$(first '.query.project_id[0]')|$(first '.query.limit[0]')"
check "and prints them as status does, dated first, undated too" "h2 h1|2|1" \
    "$(out '[.tasks[].id] | join(" ")')|$(out .count)|$(out .overdue)"
ST=$(run project)
check "with no project it says so, and asks nothing" "0|true|no project|0" \
    "$ST|$(out .configured)|$(out .error)|$(asked)"

echo
echo "complete"
# A change is a Sync command now, with a UUID, sent as a form's `commands`.
# Its queue outlives a case, as the views' answers do, so each case that
# leaves one behind is followed by `forget`.
SYNC_OK='{"POST /api/v1/sync": [{"status": 200, "sync": {}}]}'
command() { first ".body.commands[0]$1"; }
UUID_RE='^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$'
forget
scenario "$SYNC_OK"
ST=$(run complete 6X7rM8997g3RQmvh)
check "a close is one POST of one command to the Sync endpoint, as a form" \
    "0|true|1|POST|/api/v1/sync|application/x-www-form-urlencoded|1" \
    "$ST|$(out .ok)|$(asked)|$(first .method)|$(first .path)|$(first '.headers["content-type"]')|$(first '.body.commands | length')"
check "  item_close of the task, and nothing else" '{"id":"6X7rM8997g3RQmvh"}|item_close|args,type,uuid' \
    "$(command '.args | tojson')|$(command .type)|$(command ' | keys | join(",")')"
check "  with a UUID of its own, version 4" "1" "$(command .uuid | grep -cE "$UUID_RE")"
check "  carrying the token as status does" "Bearer $TOKEN" "$(first '.headers.authorization')"
check "  and printing the envelope, ok, the queue left empty" '{"ok":true}|[]' \
    "$(cat "$WORK/out")|$(jq -c . "$KEPT/queue.json")"
FIRST_UUID=$(command .uuid)
run complete 6X7rM8997g3RQmvh >/dev/null
check "  a second close is another command, by another UUID" "1" \
    "$(if [[ "$(command .uuid)" != "$FIRST_UUID" ]]; then echo 1; else echo 0; fi)"
scenario '{"POST /api/v1/sync": [{"status": 200, "sync": {"item_close": {"error_tag": "ITEM_NOT_FOUND", "error_code": 22, "error": "Task not found", "http_code": 400}}}]}'
ST=$(run complete 6X7rM8997g3RQmvh)
check "a close Todoist refuses exits 1 and says so, and no more" "1|false|could not close the task|[]" \
    "$ST|$(out .ok)|$(out .error)|$(jq -c . "$KEPT/queue.json")"
check "  with the token nowhere" " nowhere" "$(leaked)"
scenario "$(answer 'POST /api/v1/sync' 404 '{"error": "no"}')"
ST=$(run complete 6X7rM8997g3RQmvh)
check "and so is a request refused whole, which ran nothing" "1|false|could not close the task|[]" \
    "$ST|$(out .ok)|$(out .error)|$(jq -c . "$KEPT/queue.json")"
forget

echo
echo "reopen: the popup's undo"
scenario "$SYNC_OK"
ST=$(run reopen 6X7rM8997g3RQmvh)
check "a reopen is one item_uncomplete of the task, sent to the Sync endpoint" \
    "0|true|1|POST|/api/v1/sync|item_uncomplete|{\"id\":\"6X7rM8997g3RQmvh\"}|Bearer $TOKEN" \
    "$ST|$(out .ok)|$(asked)|$(first .method)|$(first .path)|$(command .type)|$(command '.args | tojson')|$(first '.headers.authorization')"
scenario '{"POST /api/v1/sync": [{"status": 200, "sync": {"*": {"error_tag": "ITEM_NOT_FOUND"}}}]}'
ST=$(run reopen 6X7rM8997g3RQmvh)
check "a refused reopen exits 1 and says so" "1|false|could not reopen the task" "$ST|$(out .ok)|$(out .error)"
for verb in complete reopen; do
    for id in "../projects" "6X7/close" "6X7?query=x"; do
        ST=$(run "$verb" "$id")
        check "$verb $id: refused, nothing sent" "1|false|0" "$ST|$(out .ok)|$(asked)"
    done
done
forget

echo
echo "postpone"
DAY_TASK='{"id": "t1", "content": "renew the lease", "priority": 1,
           "due": {"date": "'"$TODAY"'", "string": "today", "is_recurring": false, "timezone": null}}'
both() { # both <task json> -- the read answers with it, the update with 200
    jq -nc --argjson t "$1" '{"GET /api/v1/tasks/t1": [{status: 200, body: $t}],
                              "POST /api/v1/tasks/t1": [{status: 200, body: $t}]}'
}
second() { jq -r -s ".[1]$1" "$WORK/requests.jsonl"; }
scenario "$(both "$DAY_TASK")"
ST=$(run postpone t1 tomorrow)
check "postpone reads the task, then updates it: two requests" "0|true|2|GET /api/v1/tasks/t1|POST /api/v1/tasks/t1" \
    "$ST|$(out .ok)|$(asked)|$(first .method) $(first .path)|$(second .method) $(second .path)"
check "a task due on a day is given tomorrow's date, and nothing else" "{\"due_date\":\"$TOMORROW\"}" \
    "$(second '.body | tojson')"
run postpone t1 next week >/dev/null
check "next week is the Monday after today" "$(date -u -d 'next monday' +%F)" "$(second .body.due_date)"
LATER=$(date -u -d '+10 days' +%F)
run postpone t1 "$LATER" >/dev/null
check "a date is that date" "$LATER" "$(second .body.due_date)"
run postpone t1 "$TODAY" >/dev/null
check "today is a date it can be moved to" "$TODAY" "$(second .body.due_date)"
FLOATING='{"id": "t1", "content": "standup", "priority": 1,
           "due": {"date": "'"$TODAY"'T09:30:00", "string": "today at 9:30", "is_recurring": false, "timezone": null}}'
scenario "$(both "$FLOATING")"
run postpone t1 tomorrow >/dev/null
check "one at a floating time keeps its time, written as Todoist writes one, read in English" \
    "{\"due_lang\":\"en\",\"due_string\":\"$TOMORROW 09:30\"}" "$(second '.body | to_entries | sort_by(.key) | from_entries | tojson')"
scenario "$(both '{"id": "t1", "content": "someday", "priority": 1, "due": null}')"
run postpone t1 tomorrow >/dev/null
check "one with no date is given the day" "$TOMORROW" "$(second .body.due_date)"
REPEATING='{"id": "t1", "content": "water the plants", "priority": 1,
            "due": {"date": "'"$TODAY"'", "string": "every day", "is_recurring": true, "timezone": null}}'
scenario "$(both "$REPEATING")"
ST=$(run postpone t1 tomorrow)
check "a repeating task is refused after the read, with nothing written" "1|false|1|GET" \
    "$ST|$(out .ok)|$(asked)|$(first .method)"
check "  saying why" "1" "$(out .error | grep -c 'repeating')"
FIXED='{"id": "t1", "content": "call Madrid", "priority": 1,
        "due": {"date": "'"$TODAY"'T13:00:00Z", "string": "today at 2pm", "is_recurring": false, "timezone": "Europe/Madrid"}}'
scenario "$(both "$FIXED")"
ST=$(run postpone t1 tomorrow)
check "so is one fixed to a time zone" "1|false|1|1" "$ST|$(out .ok)|$(asked)|$(out .error | grep -c 'time zone')"
scenario "$(both "$DAY_TASK")"
for when in "$YESTERDAY" someday "" "next month" "$TODAY"T10:00:00; do
    ST=$(run postpone t1 $when)
    check "postpone t1 '$when': refused before anything is sent" "1|false|0" "$ST|$(out .ok)|$(asked)"
done
ST=$(run postpone ../projects tomorrow)
check "and so is an id that is not one" "1|false|0" "$ST|$(out .ok)|$(asked)"
scenario '{"GET /api/v1/tasks/t1": [{"status": 404, "body": {"error": "Task not found"}}]}'
ST=$(run postpone t1 tomorrow)
check "a task Todoist does not have: one read, and why" "1|could not read the task: http 404|1" \
    "$ST|$(out .error)|$(asked)"
scenario "$(jq -nc --argjson t "$DAY_TASK" '{"GET /api/v1/tasks/t1": [{status: 200, body: $t}],
                                            "POST /api/v1/tasks/t1": [{status: 500, body: {}}]}')"
ST=$(run postpone t1 tomorrow)
check "an update refused says so" "1|could not postpone the task: http 500|2" "$ST|$(out .error)|$(asked)"
check "  with the token nowhere" " nowhere" "$(leaked)"

echo
echo "postpone none: a task's date taken away"
sorted() { jq -r -s ".[1].body | to_entries | sort_by(.key) | from_entries | tojson" "$WORK/requests.jsonl"; }
scenario "$(both "$DAY_TASK")"
ST=$(run postpone t1 none)
check "postpone t1 none reads the task, then updates it: two requests" \
    "0|2|GET /api/v1/tasks/t1|POST /api/v1/tasks/t1|Bearer $TOKEN" \
    "$ST|$(asked)|$(first .method) $(first .path)|$(second .method) $(second .path)|$(second '.headers.authorization')"
check "  sending no date, read in English, and nothing else" '{"due_lang":"en","due_string":"no date"}' "$(sorted)"
check "  and printing the envelope, ok" '{"ok":true}' "$(cat "$WORK/out")"
for when in NONE " None "; do
    ST=$(run postpone t1 "$when")
    check "'$when' is none too" '0|2|{"due_lang":"en","due_string":"no date"}' "$ST|$(asked)|$(sorted)"
done
scenario "$(both "$FLOATING")"
ST=$(run postpone t1 none)
check "one at a floating time has its date and its time taken away" '0|2|{"due_lang":"en","due_string":"no date"}' \
    "$ST|$(asked)|$(sorted)"
scenario "$(both "$FIXED")"
ST=$(run postpone t1 none)
check "and so does one fixed to a time zone, which a new day refuses" '0|true|2|{"due_lang":"en","due_string":"no date"}' \
    "$ST|$(out .ok)|$(asked)|$(sorted)"
scenario "$(both "$REPEATING")"
ST=$(run postpone t1 none)
check "a repeating task is refused after the read, with nothing written, as a new day is" \
    "1|false|1|GET|a repeating task's date is its rule, so it is postponed in Todoist" \
    "$ST|$(out .ok)|$(asked)|$(first .method)|$(out .error)"
scenario "$(both '{"id": "t1", "content": "someday", "priority": 1, "due": null}')"
ST=$(run postpone t1 none)
check "one with no date is read, nothing written, and told so, ok" '0|1|GET|{"message":"it has no date","ok":true}' \
    "$ST|$(asked)|$(first .method)|$(jq -cS . "$WORK/out")"
scenario "$(both "$DAY_TASK")"
for when in "no date" clear "none please" no; do
    ST=$(run postpone t1 "$when")
    check "postpone t1 '$when': refused before anything is sent, naming none" \
        "1|false|postpone takes tomorrow, next week, none, or a date from today on, YYYY-MM-DD|0" \
        "$ST|$(out .ok)|$(out .error)|$(asked)"
done
scenario '{"GET /api/v1/tasks/t1": [{"status": 404, "body": {"error": "Task not found"}}]}'
ST=$(run postpone t1 none)
check "a task Todoist does not have: one read, and why" "1|could not read the task: http 404|1" \
    "$ST|$(out .error)|$(asked)"
scenario "$(jq -nc --argjson t "$DAY_TASK" '{"GET /api/v1/tasks/t1": [{status: 200, body: $t}],
                                            "POST /api/v1/tasks/t1": [{status: 500, body: {}}]}')"
ST=$(run postpone t1 none)
check "an update refused says so" "1|could not postpone the task: http 500|2" "$ST|$(out .error)|$(asked)"
check "  with the token nowhere" " nowhere" "$(leaked)"

echo
echo "add"
scenario '{"POST /api/v1/tasks/quick": [{"status": 200, "body": {"id": "n1", "content": "buy milk"}}]}'
ST=$(run add buy milk)
check "add sends the words to Quick Add, today appended" "0|true|POST|/api/v1/tasks/quick|buy milk today" \
    "$ST|$(out .ok)|$(first .method)|$(first .path)|$(first .body.text)"
check "  as JSON" "application/json" "$(first '.headers["content-type"] | split(";")[0]')"
run add call Sam tomorrow p1 >/dev/null
check "text that says when is sent as typed" "call Sam tomorrow p1" "$(first .body.text)"
for c in "401|unauthorised" "500|http 500"; do
    scenario "$(answer 'POST /api/v1/tasks/quick' "${c%%|*}" '{}')"
    ST=$(run add buy milk)
    check "a ${c%%|*} from Quick Add exits 1 with the reason" "1|false|could not add the task: ${c#*|}" \
        "$ST|$(out .ok)|$(out .error)"
done
QUICK='{"id": "n1", "content": "buy milk", "project_id": "inbox0"}'
scenario "$(jq -nc --argjson t "$QUICK" '{"POST /api/v1/tasks/quick": [{status: 200, body: $t}],
                                        "POST /api/v1/tasks/n1/move": [{status: 200, body: $t}]}')"
ST=$(run add --project=p1 buy milk)
check "with a default project, the new task is moved there: two requests" \
    "0|true|2|POST /api/v1/tasks/n1/move|{\"project_id\":\"p1\"}" \
    "$ST|$(out .ok)|$(asked)|$(second .method) $(second .path)|$(second '.body | tojson')"
check "  the text sent to Quick Add as before" "buy milk today" "$(first .body.text)"
run add --project=p1 buy milk '#Shopping' >/dev/null
check "text that names a project is Quick Add's to place: one request" "1|buy milk #Shopping today" \
    "$(asked)|$(first .body.text)"
run add --project=inbox0 buy milk >/dev/null
check "a task already in the default project is not moved" "1" "$(asked)"
run add --project= buy milk >/dev/null
check "an empty default project is none" "1" "$(asked)"
scenario "$(jq -nc --argjson t "$QUICK" '{"POST /api/v1/tasks/quick": [{status: 200, body: $t}],
                                        "POST /api/v1/tasks/n1/move": [{status: 500, body: {}}]}')"
ST=$(run add --project=p1 buy milk)
check "a move that fails leaves the task added, ok, saying where it is" \
    "0|true|2|added to the Inbox: it could not be moved to the default project" \
    "$ST|$(out .ok)|$(asked)|$(out .message)"
scenario '{"POST /api/v1/tasks/quick": [{"status": 200, "raw": "not json"}]}'
ST=$(run add --project=p1 buy milk)
check "and an answer that names no task is added, unmoved, said" \
    "0|true|1|added to the Inbox: Todoist did not say which task to move" \
    "$ST|$(out .ok)|$(asked)|$(out .message)"
scenario '{"POST /api/v1/tasks/quick": [{"status": 200, "raw": "not json"}]}'
ST=$(run add buy milk)
check "with no default project the answer is not read, as before" "0|true|1" "$ST|$(out .ok)|$(asked)"

echo
echo "check, which a person reads"
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $THREE}")"
ST=$(run check)
check "a token that works exits 0" 0 "$ST"
check "and says where it came from and how long it is" "token: present (token file, ${#TOKEN} chars)" \
    "$(head -n 1 "$WORK/out")"
check "and what is due" "  3 task(s) due today or overdue, 1 overdue" "$(sed -n 2p "$WORK/out")"
check "and never the token" " nowhere" "$(leaked)"
scenario "$(answer 'GET /api/v1/tasks/filter' 401 '{}')"
ST=$(run check)
check "a rejected token exits 1, named" "1|  request failed: unauthorised" "$ST|$(sed -n 2p "$WORK/out")"
scenario "$(answer 'GET /api/v1/tasks/filter' 503 '{}')"
ST=$(run check)
check "another status exits 1 with its number" "1|  request failed: 503" "$ST|$(sed -n 2p "$WORK/out")"
scenario '{"GET /api/v1/tasks/filter": [{"close": true}]}'
ST=$(run check)
check "no answer exits 1 as unreachable" "1|  unreachable: URLError" "$ST|$(sed -n 2p "$WORK/out")"
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $THREE}")"
chmod 644 "$TOKEN_FILE"
ST=$(run check)
check "a token file other accounts can read is said, with the chmod that closes it" \
    "0|  note: other accounts can read the token file; close it with|chmod 600 $TOKEN_FILE| nowhere" \
    "$ST|$(sed -n 2p "$WORK/out")|$(sed -n 3p "$WORK/out" | sed 's/^ *//')|$(leaked)"
chmod 600 "$TOKEN_FILE"

echo
echo "429: one retry, inside the deadline"
scenario "{\"GET /api/v1/tasks/filter\": [{\"status\": 429, \"headers\": {\"Retry-After\": \"1\"}, \"body\": {}},
                                         {\"status\": 200, \"body\": {\"results\": $THREE}}]}"
started=$(date +%s%N)
ST=$(run status)
took=$(( ($(date +%s%N) - started) / 1000000 ))
check "a 429 with Retry-After: 1 is asked again, and answers" "0|2|3|" "$ST|$(asked)|$(out .count)|$(out .error)"
if (( took >= 1000 )); then pass "  after waiting the second it asked for (${took} ms)"; else
    bad "  after waiting the second it asked for (${took} ms)"; fi
scenario '{"GET /api/v1/tasks/filter": [{"status": 429, "headers": {"Retry-After": "0"}, "body": {}}]}'
ST=$(run status)
check "a second 429 is the answer: two requests, and http 429" "0|2|http 429" "$ST|$(asked)|$(out .error)"
scenario '{"GET /api/v1/tasks/filter": [{"status": 429, "headers": {"Retry-After": "30"}, "body": {}},
                                        {"status": 200, "body": {"results": []}}]}'
started=$(date +%s%N)
ST=$(run status)
took=$(( ($(date +%s%N) - started) / 1000000 ))
check "a wait past the deadline is not waited: one request, and http 429" "0|1|http 429" \
    "$ST|$(asked)|$(out .error)"
if (( took < 5000 )); then pass "  and the answer comes at once (${took} ms)"; else
    bad "  and the answer comes at once (${took} ms)"; fi
check "  saying why on stderr" "1" "$(grep -c 'past the request.s deadline' "$WORK/err")"
# A second's delay first, since a wait of u64's largest overflowed only once
# added to a first request that took a second or more.
scenario '{"GET /api/v1/tasks/filter": [{"status": 429, "delay": 1.1, "headers": {"Retry-After": "18446744073709551615"}, "body": {}}]}'
ST=$(run status)
check "a wait of u64's largest, after a slow first answer, is one past the deadline, not a sum that ends the run" \
    "0|1|http 429" "$ST|$(asked)|$(out .error)"
scenario '{"POST /api/v1/sync": [{"status": 429, "headers": {"Retry-After": "0"}}, {"status": 200, "sync": {}}]}'
ST=$(run complete t1)
check "a close refused with 429 is sent again, once, by the same UUID" "0|true|2|1" \
    "$ST|$(out .ok)|$(asked)|$(jq -s 'map(.body.commands[0].uuid) | unique | length' "$WORK/requests.jsonl")"
forget

echo
echo "the last good answer, kept and served"
forget
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $THREE}")"
ST=$(run status)
check "a good answer is printed as read: not stale, and no cached_at" "0|false||" \
    "$ST|$(out .stale)|$(out .cached_at)|$(out .error)"
check "  and kept, 0600, in a directory of 0700" "700|600" \
    "$(stat -c %a "$KEPT" 2>&1)|$(stat -c %a "$KEPT/status.json" 2>&1)"
check "  as it was printed" "$(jq -cS 'del(.cached_at)' "$WORK/out")" \
    "$(jq -cS 'del(.cached_at)' "$KEPT/status.json" 2>&1)"
CACHED=$(jq -r .cached_at "$KEPT/status.json" 2>/dev/null)
check "  with when it was read, RFC 3339 to the second" "1" \
    "$(grep -cE '^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}[+-][0-9]{2}:[0-9]{2}$' <<<"$CACHED")"
check "  and nothing of the token" "" "$(grep -rlF "${TOKEN#stand-in-token-}" "$KEPT")"
SHOWN=$(jq -cS '[.count, .overdue, .tasks]' "$KEPT/status.json")
for c in "500|http 500" "503|http 503"; do
    scenario "$(answer 'GET /api/v1/tasks/filter' "${c%%|*}" '{}')"
    ST=$(run status)
    check "a ${c%%|*} prints the last answer, stale, with why and when" "0|true|true|${c#*|}|$CACHED|$SHOWN" \
        "$ST|$(out .configured)|$(out .stale)|$(out .error)|$(out .cached_at)|$(jq -cS '[.count, .overdue, .tasks]' "$WORK/out")"
done
scenario '{"GET /api/v1/tasks/filter": [{"status": 429, "headers": {"Retry-After": "0"}, "body": {}}]}'
ST=$(run status)
check "so does a 429 asked twice" "0|true|http 429|$SHOWN" \
    "$ST|$(out .stale)|$(out .error)|$(jq -cS '[.count, .overdue, .tasks]' "$WORK/out")"
scenario '{"GET /api/v1/tasks/filter": [{"status": 200, "raw": "<html>a captive portal</html>"}]}'
ST=$(run status)
check "and a page that is not Todoist's" "0|true|unreachable|3" "$ST|$(out .stale)|$(out .error)|$(out .count)"
scenario '{"GET /api/v1/tasks/filter": [{"close": true}]}'
ST=$(run status)
check "and a connection closed with no answer" "0|true|unreachable|3" "$ST|$(out .stale)|$(out .error)|$(out .count)"
API_SAVED=$API
API="http://127.0.0.1:1/api/v1"
ST=$(run status)
API=$API_SAVED
check "and nothing listening at all" "0|true|unreachable|3" "$ST|$(out .stale)|$(out .error)|$(out .count)"
check "  none of which writes the file again" "$CACHED" "$(jq -r .cached_at "$KEPT/status.json")"
for c in "401|unauthorised" "403|unauthorised" "404|http 404" "400|http 400"; do
    scenario "$(answer 'GET /api/v1/tasks/filter' "${c%%|*}" '{}')"
    ST=$(run status)
    check "a ${c%%|*} is said as it is, with nothing served over it" "0|false|${c#*|}|0|0" \
        "$ST|$(out .stale)|$(out .error)|$(out .count)|$(out '.tasks | length')"
done
check "  and the last answer stays kept" "$SHOWN" "$(jq -cS '[.count, .overdue, .tasks]' "$KEPT/status.json")"
printf '' > "$TOKEN_FILE"
scenario "$(answer 'GET /api/v1/tasks/filter' 500 '{}')"
ST=$(run status)
printf '%s\n' "$TOKEN" > "$TOKEN_FILE"
check "with no token, nothing is served, and nothing asked" "0|false|false|0|0" \
    "$ST|$(out .configured)|$(out .stale)|$(out .count)|$(asked)"
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": [$(task n1 'a new one' 1 "$TODAY")]}")"
run status >/dev/null
check "a good answer replaces the last" "1|n1" "$(jq -r '.count' "$KEPT/status.json")|$(jq -r '.tasks[0].id' "$KEPT/status.json")"
printf 'not json' > "$KEPT/status.json"
scenario "$(answer 'GET /api/v1/tasks/filter' 500 '{}')"
ST=$(run status)
check "a kept file that does not read serves nothing" "0|false|http 500|0" \
    "$ST|$(out .stale)|$(out .error)|$(out .count)"

scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $WEEK}")"
run upcoming 3 >/dev/null
UP=$(jq -c '.tasks' "$WORK/out")
scenario "$(answer 'GET /api/v1/tasks/filter' 500 '{}')"
ST=$(run upcoming 3)
check "each view is kept on its own: upcoming 3's answer for upcoming 3" "0|true|$UP" \
    "$ST|$(out .stale)|$(jq -c '.tasks' "$WORK/out")"
ST=$(run upcoming 5)
check "  and none for upcoming 5, which was never answered" "0|false|0" "$ST|$(out .stale)|$(out '.tasks | length')"
scenario "$(answer 'GET /api/v1/tasks' 200 "{\"results\": $THREE}")"
run project 6Jf8VQXxpwv56VQ7 >/dev/null
scenario "$(answer 'GET /api/v1/tasks' 502 '{}')"
ST=$(run project 6Jf8VQXxpwv56VQ7)
check "  a project's for that project" "0|true|http 502|3|600" \
    "$ST|$(out .stale)|$(out .error)|$(out .count)|$(stat -c %a "$KEPT/project-6Jf8VQXxpwv56VQ7.json" 2>&1)"
for id in "../status" "a/b" "x?y=1"; do
    ST=$(run project "$id")
    check "  and an id that is not one is refused, with nothing sent: $id" "0|not a project id|0" \
        "$ST|$(out .error)|$(asked)"
done
check "  so that no file is made outside the directory" "" "$(find "$WORK/cache" -name 'status.json' -newer "$KEPT/project-6Jf8VQXxpwv56VQ7.json" -not -path "$KEPT/*")"
scenario "$(answer 'GET /api/v1/projects' 200 '{"results": [{"id": "p0", "name": "Inbox", "color": "charcoal", "inbox_project": true}]}')"
run projects >/dev/null
scenario "$(answer 'GET /api/v1/projects' 503 '{}')"
ST=$(run projects)
check "  and the projects', so a default can still be chosen offline" "0|true|true|http 503|p0|$(jq -r .cached_at "$KEPT/projects.json")" \
    "$ST|$(out .configured)|$(out .stale)|$(out .error)|$(out '.projects[0].id')|$(out .cached_at)"
check "  projects in their own shape" "configured,projects,error,stale,cached_at,offline,synced_at" "$(out 'keys_unsorted | join(",")')"

scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $THREE}")"
chmod 755 "$KEPT"
run status >/dev/null
check "a directory open to other accounts is closed to them" "700" "$(stat -c %a "$KEPT")"
forget
mkdir -p "$WORK/elsewhere-dir"
ln -s "$WORK/elsewhere-dir" "$KEPT"
ST=$(run status)
check "a link at the directory's name is not followed: the answer printed, nothing written" "0|3|0" \
    "$ST|$(out .count)|$(find "$WORK/elsewhere-dir" -type f | wc -l)"
check "  saying so on stderr" "1" "$(grep -c 'not a directory of this account' "$WORK/err")"
rm -f "$KEPT"
EXTRA=(XDG_CACHE_HOME=relative/cache)
run status >/dev/null
EXTRA=()
check "a relative XDG_CACHE_HOME is none: ~/.cache is used, and nothing made beside the program" "600|none" \
    "$(stat -c %a "$WORK/home/.cache/jayos-todoist/status.json" 2>&1)|$(if [[ -e "$WORK/relative" ]]; then echo made; else echo none; fi)"
forget

echo
echo "due-soon: each task once, a lead ahead of its time"
forget
# A floating time, a while from now, to the minute: TZ=UTC is the clock here.
at() { date -u -d "$1" +%FT%H:%M:00; }
fixed() { # fixed <id> <content> <while from now> -- a time fixed to a zone, sent in UTC
    jq -nc --arg id "$1" --arg c "$2" --arg d "$(date -u -d "$3" +%FT%H:%M:00Z)" \
        '{id: $id, content: $c, priority: 4, url: ("https://app.todoist.com/app/task/" + $id),
          due: {date: $d, string: "at a time", is_recurring: false, timezone: "Europe/Madrid"}}'
}
SOON=$(jq -nc --argjson a "$(task d1 'standup' 1 "$(at '+5 min')")" \
    --argjson b "$(task d2 'later on' 1 "$(at '+40 min')")" \
    --argjson c "$(task d3 'all day' 4 "$TODAY")" \
    --argjson d "$(task d4 'just gone' 4 "$(at '-2 min')")" \
    --argjson e "$(fixed d5 'call Madrid' '+8 min')" \
    --argjson f "$(task d6 'no date' 4 "")" '[$a, $b, $c, $d, $e, $f]')
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $SOON}")"
ST=$(run due-soon 10)
check "due-soon 10 asks for today and tomorrow, a page of 200" "0|1|today | tomorrow|en|200" \
    "$ST|$(asked)|$(first '.query.query[0]')|$(first '.query.lang[0]')|$(first '.query.limit[0]')"
check "  and names the tasks due at a time in the next ten minutes, earliest first" "d1 d5|2|0" \
    "$(out '[.tasks[].id] | join(" ")')|$(out .count)|$(out .overdue)"
check "  in status's shape, read now" "configured,count,overdue,tasks,error,stale,cached_at,offline,synced_at,queued|true|false" \
    "$(out 'keys_unsorted | join(",")')|$(out .configured)|$(out .stale)"
check "  with each task's time on this machine's clock" "$(date -u -d '+8 min' +%H:%M)" \
    "$(out '.tasks[] | select(.id == "d5") | .time')"
ST=$(run due-soon 10)
check "the next minute's run names neither again" "0|0|" "$ST|$(out .count)|$(out '[.tasks[].id] | join(" ")')"
check "  the record is 0600, with nothing of the token" "600|" \
    "$(stat -c %a "$KEPT/reminded.json" 2>&1)|$(grep -lF "${TOKEN#stand-in-token-}" "$KEPT/reminded.json")"
ST=$(run due-soon 60)
check "a longer lead names the one further off, and only it" "0|d2" "$ST|$(out '[.tasks[].id] | join(" ")')"
MOVED=$(jq -c --arg d "$(at '+7 min')" 'map(if .id == "d1" then .due.date = $d else . end)' <<<"$SOON")
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $MOVED}")"
ST=$(run due-soon 10)
check "a task moved to another time is named again, for it" "0|d1" "$ST|$(out '[.tasks[].id] | join(" ")')"
jq -c '. + [{"id": "old", "due": "2020-01-01T09:00:00", "at": 1577869200}]' "$KEPT/reminded.json" \
    > "$WORK/reminded.next" && mv "$WORK/reminded.next" "$KEPT/reminded.json"
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": [$(task d7 'new' 1 "$(at '+3 min')")]}")"
run due-soon 10 >/dev/null
check "a record more than a day past its time is dropped as the next is made" "d7|false" \
    "$(out '[.tasks[].id] | join(" ")')|$(jq -r 'any(.[]; .id == "old")' "$KEPT/reminded.json")"
LATE=$(jq -nc --argjson a "$(task e1 'in a day less a minute' 1 "$(at '+1439 min')")" \
    --argjson b "$(task e2 'in a day and an hour' 1 "$(at '+1500 min')")" '[$a, $b]')
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $LATE}")"
ST=$(run due-soon 100000)
check "a lead is a day at most" "0|e1" "$ST|$(out '[.tasks[].id] | join(" ")')"
LOCAL=$(jq -nc --argjson a "$(task f1 'floating, here' 1 "$(TZ=XXX-10 date -d '+4 min' +%FT%H:%M:00)")" \
    --argjson b "$(fixed f2 'fixed, anywhere' '+6 min')" '[$a, $b]')
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $LOCAL}")"
EXTRA=(TZ=XXX-10)
ST=$(run due-soon 10)
EXTRA=()
check "on a clock ten hours ahead: a floating time as written, a fixed one at its instant" "0|f1 f2" \
    "$ST|$(out '[.tasks[].id] | join(" ")')"
for c in "500|http 500" "401|unauthorised"; do
    scenario "$(answer 'GET /api/v1/tasks/filter' "${c%%|*}" '{}')"
    ST=$(run due-soon 10)
    check "a ${c%%|*} names nothing, says why, and serves nothing kept" "0|true|${c#*|}|false|0" \
        "$ST|$(out .configured)|$(out .error)|$(out .stale)|$(out .count)"
done
forget
mkdir -p "$WORK/elsewhere-dir"
ln -s "$WORK/elsewhere-dir" "$KEPT"
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $SOON}")"
ST=$(run due-soon 10)
check "where no record can be kept, nothing is named, and error says so" "0|no record|0|0" \
    "$ST|$(out .error)|$(out .count)|$(find "$WORK/elsewhere-dir" -type f | wc -l)"
rm -f "$KEPT"
forget

echo
echo "matrix: every task due by the window's end, and p1 to p3 whenever"
day() { date -u -d "$1" +%F; }
MATRIX=$(jq -nc --argjson a "$(task x1 'overdue, p4' 1 "$YESTERDAY")" \
    --argjson b "$(task x2 'today, p4' 1 "$TODAY")" \
    --argjson c "$(task x3 'the sixth day after, p4' 1 "$(day '+6 days')")" \
    --argjson d "$(task x4 'the seventh day after, p4' 1 "$(day '+7 days')")" \
    --argjson e "$(task x5 'no date, p4' 1 "")" \
    --argjson f "$(task x6 'no date, p1' 4 "")" \
    --argjson g "$(task x7 'next month, p3' 2 "$(day '+40 days')")" \
    --argjson h "$(task x8 'today, p2' 3 "$TODAY")" \
    --argjson i "$(task x9 'next month, p1' 4 "$(day '+40 days')")" \
    --argjson j "$(task x10 'overdue, p1' 4 "$YESTERDAY")" \
    --argjson k "$(task x11 'tomorrow, p4' 1 "$TOMORROW")" '[$a, $b, $c, $d, $e, $f, $g, $h, $i, $j, $k]')
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $MATRIX}")"
ST=$(run matrix)
check "with no number it is seven days, the overdue and p1 to p3 joined, in English, a page of 200" \
    "0|1|GET|/api/v1/tasks/filter|overdue | today | next 7 days | p1 | p2 | p3|en|200" \
    "$ST|$(asked)|$(first .method)|$(first .path)|$(first '.query.query[0]')|$(first '.query.lang[0]')|$(first '.query.limit[0]')"
check "keeping the window's p4s and every p1 to p3, by priority, then by day, the undated last" \
    "x10 x9 x6 x8 x7 x1 x2 x11 x3" "$(out '[.tasks[].id] | join(" ")')"
check "  the backlog left out: a p4 with no date, and one past the window" "false|false" \
    "$(out 'any(.tasks[]; .id == "x5")')|$(out 'any(.tasks[]; .id == "x4")')"
check "  counting what it lists, and the overdue among them" "9|9|2|" \
    "$(out .count)|$(out '.tasks | length')|$(out .overdue)|$(out .error)"
check "  priority in the API's scale, 4 for p1, as every task prints it" "4|3|2|1" \
    "$(out '[.tasks[] | select(.id == "x10" or .id == "x8" or .id == "x7" or .id == "x1") | .priority] | map(tostring) | join("|")')"
check "  in status's shape, each task in task-keys.txt's" \
    "configured,count,overdue,tasks,error,stale,cached_at,offline,synced_at,queued|id,content,priority,due,url,day,time,recurring,project_id,parent_id,added,description,labels,section_id,recurrence,duration,deadline,comment_count" \
    "$(out 'keys_unsorted | join(",")')|$(out '.tasks[0] | keys_unsorted | join(",")')"
check "  and the token nowhere else" "Bearer $TOKEN| nowhere" "$(first '.headers.authorization')|$(leaked)"
run matrix 3 >/dev/null
check "matrix 3 asks for three days, and keeps them" "overdue | today | next 3 days | p1 | p2 | p3|x10 x9 x6 x8 x7 x1 x2 x11" \
    "$(first '.query.query[0]')|$(out '[.tasks[].id] | join(" ")')"
run matrix 1 >/dev/null
check "matrix 1 is today alone, with the overdue and p1 to p3" "overdue | today | p1 | p2 | p3|x10 x9 x6 x8 x7 x1 x2" \
    "$(first '.query.query[0]')|$(out '[.tasks[].id] | join(" ")')"
for c in "90|next 28 days" "28|next 28 days" "soon|next 7 days"; do
    run matrix "${c%%|*}" >/dev/null
    check "matrix ${c%%|*} asks for the ${c#*|}" "overdue | today | ${c#*|} | p1 | p2 | p3" "$(first '.query.query[0]')"
done
for n in 0 -3; do
    run matrix "$n" >/dev/null
    check "matrix $n is a day, today" "overdue | today | p1 | p2 | p3" "$(first '.query.query[0]')"
done
PAGEFUL=$(jq -nc --arg d "$TODAY" '[range(200) | {id: ("w\(.)"), content: ("task \(1000 + .)"), priority: 4,
    url: "", due: {date: $d, is_recurring: false}}]')
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $PAGEFUL}")"
ST=$(run matrix)
check "a page of 200 is listed whole" "0|200|200|w0|w199" \
    "$ST|$(out .count)|$(out '.tasks | length')|$(out '.tasks[0].id')|$(out '.tasks[199].id')"
check "  and kept so, 0600" "200|600" "$(jq '.tasks | length' "$KEPT/matrix-7.json" 2>&1)|$(stat -c %a "$KEPT/matrix-7.json" 2>&1)"
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $MATRIX}")"
run matrix 3 >/dev/null
SHOWN=$(jq -cS '[.count, .overdue, .tasks]' "$KEPT/matrix-3.json")
for c in "500|http 500" "429|http 429"; do
    scenario "$(jq -nc --argjson s "${c%%|*}" '{"GET /api/v1/tasks/filter": [{status: $s, headers: {"Retry-After": "0"}, body: {}}]}')"
    ST=$(run matrix 3)
    check "a ${c%%|*} prints matrix 3's last answer, stale, with why and when" \
        "0|true|true|${c#*|}|$(jq -r .cached_at "$KEPT/matrix-3.json")|$SHOWN" \
        "$ST|$(out .configured)|$(out .stale)|$(out .error)|$(out .cached_at)|$(jq -cS '[.count, .overdue, .tasks]' "$WORK/out")"
done
scenario "$(answer 'GET /api/v1/tasks/filter' 500 '{}')"
ST=$(run matrix 5)
check "  and none for matrix 5, which was never answered" "0|false|http 500|0" \
    "$ST|$(out .stale)|$(out .error)|$(out '.tasks | length')"
scenario "$(answer 'GET /api/v1/tasks/filter' 401 '{}')"
ST=$(run matrix 3)
check "a rejected token is unauthorised, with nothing served over it" "0|true|false|unauthorised|0" \
    "$ST|$(out .configured)|$(out .stale)|$(out .error)|$(out '.tasks | length')"
forget

echo
echo "calendar: the overdue, today and the days after, by day and time"
CAL=$(jq -nc --argjson a "$(task c1 'overdue' 1 "$YESTERDAY")" \
    --argjson b "$(task c2 'today, all day, p4' 1 "$TODAY")" \
    --argjson c "$(task c3 'today, all day, p1' 4 "$TODAY")" \
    --argjson d "$(task c4 'today at nine, p4' 1 "${TODAY}T09:00:00")" \
    --argjson e "$(task c5 'today at eight' 1 "${TODAY}T08:00:00")" \
    --argjson f "$(task c6 'today at nine, p1' 4 "${TODAY}T09:00:00")" \
    --argjson g "$(task c7 'the 41st day after' 1 "$(day '+41 days')")" \
    --argjson h "$(task c8 'the 42nd day after, p1' 4 "$(day '+42 days')")" \
    --argjson i "$(task c9 'no date, p1' 4 "")" \
    --argjson j "$(task c10 'tomorrow' 1 "$TOMORROW")" '[$a, $b, $c, $d, $e, $f, $g, $h, $i, $j]')
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $CAL}")"
ST=$(run calendar)
check "with no number it is forty-two days and the overdue, in English, a page of 200" \
    "0|1|GET|/api/v1/tasks/filter|overdue | today | next 42 days|en|200" \
    "$ST|$(asked)|$(first .method)|$(first .path)|$(first '.query.query[0]')|$(first '.query.lang[0]')|$(first '.query.limit[0]')"
check "by day; within one the day's own, then by time; ties by priority" "c1 c3 c2 c5 c6 c4 c10 c7" \
    "$(out '[.tasks[].id] | join(" ")')"
check "  nothing past the window, whatever its priority, and nothing undated" "8|8|1" \
    "$(out .count)|$(out '.tasks | length')|$(out .overdue)"
check "  each with its day and time" "$YESTERDAY||$TODAY|08:00|$(day '+41 days')|" \
    "$(out '.tasks[0].day')|$(out '.tasks[0].time')|$(out '.tasks[3].day')|$(out '.tasks[3].time')|$(out '.tasks[7].day')|$(out '.tasks[7].time')"
check "  in status's shape, each task in task-keys.txt's" \
    "configured,count,overdue,tasks,error,stale,cached_at,offline,synced_at,queued|id,content,priority,due,url,day,time,recurring,project_id,parent_id,added,description,labels,section_id,recurrence,duration,deadline,comment_count" \
    "$(out 'keys_unsorted | join(",")')|$(out '.tasks[0] | keys_unsorted | join(",")')"
run calendar 10 >/dev/null
check "calendar 10 asks for ten days, and keeps them" "overdue | today | next 10 days|c1 c3 c2 c5 c6 c4 c10" \
    "$(first '.query.query[0]')|$(out '[.tasks[].id] | join(" ")')"
run calendar 1 >/dev/null
check "calendar 1 is today alone, with the overdue" "overdue | today|c1 c3 c2 c5 c6 c4" \
    "$(first '.query.query[0]')|$(out '[.tasks[].id] | join(" ")')"
for c in "200|next 92 days" "92|next 92 days" "soon|next 42 days"; do
    run calendar "${c%%|*}" >/dev/null
    check "calendar ${c%%|*} asks for the ${c#*|}" "overdue | today | ${c#*|}" "$(first '.query.query[0]')"
done
run calendar 0 >/dev/null
check "calendar 0 is a day, today" "overdue | today" "$(first '.query.query[0]')"
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $TIMED}")"
EXTRA=(TZ=XXX-10)
ST=$(run calendar)
EXTRA=()
check "on a clock ten hours ahead, a time fixed to a zone falls on that clock's day: today, not overdue" \
    "0|c b a|$AHEAD_TODAY|08:30|0" \
    "$ST|$(out '[.tasks[].id] | join(" ")')|$(out '.tasks[1].day')|$(out '.tasks[1].time')|$(out .overdue)"
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $PAGEFUL}")"
ST=$(run calendar)
check "a page of 200 is listed whole" "0|200|200" "$ST|$(out .count)|$(out '.tasks | length')"
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $CAL}")"
run calendar >/dev/null
SHOWN=$(jq -cS '[.count, .overdue, .tasks]' "$KEPT/calendar-42.json")
check "kept, 0600, as it was printed" "600|$(jq -cS 'del(.cached_at)' "$WORK/out")" \
    "$(stat -c %a "$KEPT/calendar-42.json" 2>&1)|$(jq -cS 'del(.cached_at)' "$KEPT/calendar-42.json" 2>&1)"
scenario '{"GET /api/v1/tasks/filter": [{"close": true}]}'
ST=$(run calendar)
check "no answer prints calendar 42's last, stale, with why and when" \
    "0|true|unreachable|$(jq -r .cached_at "$KEPT/calendar-42.json")|$SHOWN" \
    "$ST|$(out .stale)|$(out .error)|$(out .cached_at)|$(jq -cS '[.count, .overdue, .tasks]' "$WORK/out")"
ST=$(run calendar 30)
check "  and none for calendar 30, which was never answered" "0|false|0" "$ST|$(out .stale)|$(out '.tasks | length')"
scenario "$(answer 'GET /api/v1/tasks/filter' 403 '{}')"
ST=$(run calendar)
check "a refused token is unauthorised, with nothing served over it" "0|false|unauthorised|0" \
    "$ST|$(out .stale)|$(out .error)|$(out '.tasks | length')"
forget

echo
echo "priority: a task's priority, p1 the highest"
forget
scenario "$SYNC_OK"
ST=$(run priority t1 p1)
check "priority t1 p1 is one item_update to the Sync endpoint, the token as every request carries it" \
    "0|1|POST|/api/v1/sync|Bearer $TOKEN|item_update" \
    "$ST|$(asked)|$(first .method)|$(first .path)|$(first '.headers.authorization')|$(command .type)"
check "  sending p1 as the API's 4, and nothing else" '{"id":"t1","priority":4}' "$(command '.args | tojson')"
check "  and printing the envelope, ok" '{"ok":true}' "$(cat "$WORK/out")"
for c in "1|4" "2|3" "3|2" "4|1" "p2|3" "p3|2" "p4|1" "P1|4" "P4|1"; do
    ST=$(run priority t1 "${c%%|*}")
    check "priority t1 ${c%%|*} sends ${c#*|}" "0|true|1|${c#*|}" "$ST|$(out .ok)|$(asked)|$(command .args.priority)"
done
ST=$(run priority t1 2)
check "a repeating task is changed as any other: one command, no read, and its date not named" "0|true|1|POST|id,priority" \
    "$ST|$(out .ok)|$(asked)|$(first .method)|$(command '.args | keys | join(",")')"
ST=$(run priority)
check "no id: refused before anything is sent" "1|false|priority needs a task id|0" \
    "$ST|$(out .ok)|$(out .error)|$(asked)"
for id in "../projects" "6X7/close" "6X7?query=x"; do
    ST=$(run priority "$id" p1)
    check "priority $id: refused, nothing sent" "1|false|priority needs a task id|0" \
        "$ST|$(out .ok)|$(out .error)|$(asked)"
done
for level in "" 0 5 p0 p5 pp1 high -1 "1 2" "p1 p2"; do
    # Split on purpose: "" is no level at all, and "1 2" two words, each of
    # which the verb joins and refuses.
    # shellcheck disable=SC2086
    ST=$(run priority t1 $level)
    check "priority t1 '$level': refused before anything is sent, in the envelope's two keys" \
        "1|false|priority takes 1, 2, 3 or 4, or p1 to p4, p1 the highest|0|error,ok" \
        "$ST|$(out .ok)|$(out .error)|$(asked)|$(out 'keys | join(",")')"
done
for c in "404|http 404" "400|http 400" "401|unauthorised" "403|unauthorised"; do
    scenario "$(answer 'POST /api/v1/sync' "${c%%|*}" '{"error": "no"}')"
    ST=$(run priority t1 p1)
    check "a ${c%%|*} exits 1 and says so, and keeps nothing" "1|false|could not set the task's priority: ${c#*|}|1|[]" \
        "$ST|$(out .ok)|$(out .error)|$(asked)|$(jq -c . "$KEPT/queue.json")"
    check "  with the token nowhere" " nowhere" "$(leaked)"
done
scenario '{"POST /api/v1/sync": [{"status": 200, "sync": {"item_update": {"error_tag": "ITEM_NOT_FOUND", "error": "Task not found"}}}]}'
ST=$(run priority t1 p1)
check "a command Todoist refuses says its tag, and only its tag" "1|could not set the task's priority: refused (ITEM_NOT_FOUND)" \
    "$ST|$(out .error)"
for c in '{"status": 500, "body": {}}|http 500' '{"close": true}|unreachable'; do
    forget
    scenario "{\"POST /api/v1/sync\": [${c%%|*}]}"
    ST=$(run priority t1 p1)
    check "a request that may have run, ${c#*|}, is kept and said as queued, exit 0" \
        "0|true|true|1|$(first '.body.commands[0].uuid')" \
        "$ST|$(out .ok)|$(out .queued)|$(jq length "$KEPT/queue.json")|$(jq -r '.[0].uuid' "$KEPT/queue.json")"
done
forget
scenario '{"POST /api/v1/sync": [{"status": 429, "headers": {"Retry-After": "0"}, "body": {}}, {"status": 200, "sync": {}}]}'
ST=$(run priority t1 p1)
check "a 429 is sent again, once, the same command" "0|true|2|4|4|1" \
    "$ST|$(out .ok)|$(asked)|$(first .body.commands[0].args.priority)|$(second .body.commands[0].args.priority)|$(jq -s 'map(.body.commands[0].uuid) | unique | length' "$WORK/requests.jsonl")"
check "  and no view is kept: a change is not a view" "queue.json queue.lock" \
    "$(find "$KEPT" -type f -printf '%f\n' | sort | tr '\n' ' ' | sed 's/ $//')"
forget

echo
echo "review: every open task, page after page"
forget
# Each with its parent or none, and the moment it was made, an instant in UTC.
REVIEW1=$(jq -nc --arg t "$TODAY" --arg y "$YESTERDAY" '[
    {id: "v1", content: "tidy the shed", priority: 1, due: null, url: "", project_id: "p1",
     parent_id: null, added_at: "2026-01-02T03:04:05.000000Z"},
    {id: "v2", content: "draft the report", priority: 4, url: "", parent_id: null,
     due: {date: $y, is_recurring: false}, added_at: ($y + "T22:30:00.000000Z")},
    {id: "v3", content: "write the intro", priority: 4, url: "", parent_id: "v2",
     due: {date: $t, is_recurring: false}, added_at: null},
    {id: "v4", content: "draft the report", priority: 2, due: null, url: ""}]')
REVIEW2=$(jq -nc --arg t "$TODAY" --arg m "$TOMORROW" '[
    {id: "v5", content: "book the venue", priority: 3, url: "", due: {date: $m, is_recurring: false}},
    {id: "v6", content: "buy milk", priority: 1, url: "", due: {date: $t, is_recurring: false}}]')
TWO_PAGES=$(jq -nc --argjson a "$REVIEW1" --argjson b "$REVIEW2" '{"GET /api/v1/tasks": [
    {status: 200, body: {results: $a, next_cursor: "c-2"}},
    {status: 200, body: {results: $b, next_cursor: null}}]}')
scenario "$TWO_PAGES"
ST=$(run review)
check "review asks for the tasks a page of 200, then the next page with the cursor the first gave" \
    "0|2|GET /api/v1/tasks|200|false|GET /api/v1/tasks|200|c-2|Bearer $TOKEN" \
    "$ST|$(asked)|$(first .method) $(first .path)|$(first '.query.limit[0]')|$(first '.query | has("cursor")')|$(second .method) $(second .path)|$(second '.query.limit[0]')|$(second '.query.cursor[0]')|$(second '.headers.authorization')"
check "  and asks nothing else: no project, no filter" "limit|cursor,limit" \
    "$(first '.query | keys | join(",")')|$(second '.query | keys | join(",")')"
check "listing both pages as matrix sorts: by priority, then day, the undated last" "v2 v3 v5 v4 v6 v1" \
    "$(out '[.tasks[].id] | join(" ")')"
check "  counting what it lists, and the overdue among them" "6|6|1|" \
    "$(out .count)|$(out '.tasks | length')|$(out .overdue)|$(out .error)"
check "  in status's shape, each task in task-keys.txt's" \
    "configured,count,overdue,tasks,error,stale,cached_at,offline,synced_at,queued|id,content,priority,due,url,day,time,recurring,project_id,parent_id,added,description,labels,section_id,recurrence,duration,deadline,comment_count" \
    "$(out 'keys_unsorted | join(",")')|$(out '.tasks[0] | keys_unsorted | join(",")')"
# Each of v1 to v4, in that order, by its id.
each() { out "[(\"v1\", \"v2\", \"v3\", \"v4\") as \$i | .tasks[] | select(.id == \$i) | .$1] | join(\"|\")"; }
check "  each with its parent, empty at the top" "||v2|" "$(each parent_id)"
check "  and the day it was made on this clock, empty where Todoist gives none" "2026-01-02|$YESTERDAY||" \
    "$(each added)"
check "  and the token nowhere else" " nowhere" "$(leaked)"
scenario "$TWO_PAGES"
EXTRA=(TZ=XXX-10)
ST=$(run review)
EXTRA=()
check "on a clock ten hours ahead, a task made at half past ten last night in UTC was made today there" \
    "0|$TODAY|2026-01-02" \
    "$ST|$(out '.tasks[] | select(.id == "v2") | .added')|$(out '.tasks[] | select(.id == "v1") | .added')"
PAGE200=$(jq -nc --arg d "$TODAY" '[range(200) | {id: ("w\(.)"), content: ("task \(1000 + .)"), priority: 1,
    url: "", due: {date: $d, is_recurring: false}}]')
scenario "$(jq -nc --argjson p "$PAGE200" '{"GET /api/v1/tasks": [{status: 200, body: {results: $p, next_cursor: "more"}}]}')"
ST=$(run review)
check "a cursor on every page is followed five times, and the thousand those pages hold listed and counted" \
    "0|5|1000|1000|more" "$ST|$(asked)|$(out .count)|$(out '.tasks | length')|$(jq -r -s '.[4].query.cursor[0]' "$WORK/requests.jsonl")"
check "  and kept so, 0600" "1000|600" "$(jq '.tasks | length' "$KEPT/review.json" 2>&1)|$(stat -c %a "$KEPT/review.json" 2>&1)"
scenario "$(jq -nc '{"GET /api/v1/tasks": [{status: 200, body: {results: [], next_cursor: "more"}}]}')"
ST=$(run review)
check "pages that come back empty with a cursor each time still end, at five" "0|5|0" "$ST|$(asked)|$(out .count)"
scenario "$(jq -nc --argjson a "$REVIEW1" '{"GET /api/v1/tasks": [{status: 200, body: {results: $a, next_cursor: ""}}]}')"
ST=$(run review)
check "an empty cursor is no next page" "0|1|4" "$ST|$(asked)|$(out .count)"
forget
scenario "$TWO_PAGES"
run review >/dev/null
SHOWN=$(jq -cS '[.count, .overdue, .tasks]' "$KEPT/review.json")
check "kept, 0600, as it was printed" "600|$(jq -cS 'del(.cached_at)' "$WORK/out")" \
    "$(stat -c %a "$KEPT/review.json" 2>&1)|$(jq -cS 'del(.cached_at)' "$KEPT/review.json" 2>&1)"
scenario '{"GET /api/v1/tasks": [{"status": 500, "body": {}}]}'
ST=$(run review)
check "a 500 prints the last answer, stale, with why and when" "0|true|true|http 500|$(jq -r .cached_at "$KEPT/review.json")|$SHOWN" \
    "$ST|$(out .configured)|$(out .stale)|$(out .error)|$(out .cached_at)|$(jq -cS '[.count, .overdue, .tasks]' "$WORK/out")"
scenario "$(jq -nc --argjson a "$REVIEW1" '{"GET /api/v1/tasks": [{status: 200, body: {results: $a, next_cursor: "c-2"}},
                                                                 {status: 503, body: {}}]}')"
ST=$(run review)
check "a second page that fails fails the whole, and the last answer is printed in its place" "0|2|true|http 503|6" \
    "$ST|$(asked)|$(out .stale)|$(out .error)|$(out .count)"
scenario "$(jq -nc --argjson a "$REVIEW1" '{"GET /api/v1/tasks": [{status: 200, body: {results: $a, next_cursor: "c-2"}},
                                                                 {status: 200, raw: "<html>a captive portal</html>"}]}')"
ST=$(run review)
check "  and so does one that is not JSON" "0|2|true|unreachable|6" "$ST|$(asked)|$(out .stale)|$(out .error)|$(out .count)"
scenario '{"GET /api/v1/tasks": [{"status": 401, "body": {}}]}'
ST=$(run review)
check "a rejected token is unauthorised, with nothing served over it" "0|true|false|unauthorised|0" \
    "$ST|$(out .configured)|$(out .stale)|$(out .error)|$(out '.tasks | length')"
forget

echo
echo "subtask: one task under another, its id said"
MADE='{"id": "n9", "content": "Write the intro", "parent_id": "t1", "project_id": "p1"}'
made() { jq -nc --argjson t "$MADE" '{"POST /api/v1/tasks": [{status: 200, body: $t}]}'; }
body() { jq -r -s ".[0].body | to_entries | sort_by(.key) | from_entries | tojson" "$WORK/requests.jsonl"; }
scenario "$(made)"
ST=$(run subtask t1 Write the intro)
check "subtask t1 Write the intro is one POST to /tasks, the token as every request carries it, as JSON" \
    "0|1|POST|/api/v1/tasks|Bearer $TOKEN|application/json" \
    "$ST|$(asked)|$(first .method)|$(first .path)|$(first '.headers.authorization')|$(first '.headers["content-type"] | split(";")[0]')"
check "  sending the words under the parent, and nothing else" '{"content":"Write the intro","parent_id":"t1"}' "$(body)"
check "  and printing the envelope with the id of the task made" '1|{"id":"n9","ok":true}' \
    "$(jq -s length "$WORK/out")|$(jq -cS . "$WORK/out")"
ST=$(run subtask t1 "p1 #Home @errand call Sam tomorrow")
check "words Quick Add would read are written as typed, not to Quick Add" \
    "0|/api/v1/tasks|p1 #Home @errand call Sam tomorrow|false" \
    "$ST|$(first .path)|$(first .body.content)|$(first '.body | has("due_date")')"
NEXT_MONDAY=$(date -u -d 'next monday' +%F)
for c in "today|$TODAY" "tomorrow|$TOMORROW" "next week|$NEXT_MONDAY" "$LATER|$LATER"; do
    ST=$(run subtask t1 --due "${c%%|*}" Draft it)
    check "--due ${c%%|*} gives it ${c#*|}" "0|{\"content\":\"Draft it\",\"due_date\":\"${c#*|}\",\"parent_id\":\"t1\"}" "$ST|$(body)"
done
ST=$(run subtask t1 --due next week Draft it)
check "  next week as two words, as a person types it" "0|$NEXT_MONDAY|Draft it" "$ST|$(first .body.due_date)|$(first .body.content)"
ST=$(run subtask t1 "--due=$TOMORROW" Draft it)
check "  --due=<when> too" "0|$TOMORROW|Draft it" "$ST|$(first .body.due_date)|$(first .body.content)"
ST=$(run subtask t1 Draft it --due tomorrow)
check "  and after the text" "0|$TOMORROW|Draft it" "$ST|$(first .body.due_date)|$(first .body.content)"
SUB_ID="subtask needs a task id"
SUB_TEXT="subtask needs some text"
SUB_DUE="subtask's --due takes today, tomorrow, next week, or a date from today on, YYYY-MM-DD"
for c in "$SUB_ID|" "$SUB_ID|../projects Write it" "$SUB_ID|6X7/close Write it" "$SUB_TEXT|t1" \
    "$SUB_TEXT|t1 --due tomorrow" "$SUB_DUE|t1 --due $YESTERDAY Write it" "$SUB_DUE|t1 --due none Write it" \
    "$SUB_DUE|t1 --due someday Write it" "$SUB_DUE|t1 Write it --due"; do
    # Split on purpose: the words after the verb, as a caller sends them.
    # shellcheck disable=SC2086
    ST=$(run subtask ${c#*|})
    check "subtask '${c#*|}': refused before anything is sent" "1|false|${c%%|*}|0" "$ST|$(out .ok)|$(out .error)|$(asked)"
done
scenario '{"POST /api/v1/tasks": [{"status": 200, "raw": "not json"}]}'
ST=$(run subtask t1 Write it)
check "an answer that does not read is a task made and not named: ok, and said" \
    '0|1|{"message":"added: Todoist did not say which task","ok":true}' "$ST|$(asked)|$(jq -cS . "$WORK/out")"
for answer in '{}' '{"id": "../x"}' '{"id": ""}' '{"id": null}'; do
    scenario "$(answer 'POST /api/v1/tasks' 200 "$answer")"
    ST=$(run subtask t1 Write it)
    check "  and so is $answer" "0|true|added: Todoist did not say which task|null" \
        "$ST|$(out .ok)|$(out .message)|$(out .id)"
done
for c in "401|unauthorised" "404|http 404" "500|http 500"; do
    scenario "$(answer 'POST /api/v1/tasks' "${c%%|*}" '{"error": "no"}')"
    ST=$(run subtask t1 Write it)
    check "a ${c%%|*} exits 1 and says so" "1|false|could not add the subtask: ${c#*|}|1" \
        "$ST|$(out .ok)|$(out .error)|$(asked)"
    check "  with the token nowhere" " nowhere" "$(leaked)"
done
scenario '{"POST /api/v1/tasks": [{"close": true}]}'
ST=$(run subtask t1 Write it)
check "no answer is unreachable" "1|could not add the subtask: unreachable" "$ST|$(out .error)"
scenario "$(jq -nc --argjson t "$MADE" '{"POST /api/v1/tasks": [{status: 429, headers: {"Retry-After": "0"}, body: {}},
                                                                {status: 200, body: $t}]}')"
ST=$(run subtask t1 --due tomorrow Write it)
check "a 429 is sent again, once, the same body, and the id said" "0|2|true|n9" \
    "$ST|$(asked)|$(jq -s '.[0].body == .[1].body' "$WORK/requests.jsonl")|$(out .id)"
check "  and nothing is kept: a change is not a view" "none" \
    "$(if [[ -e "$KEPT" ]]; then echo kept; else echo none; fi)"

echo
echo "delete: a task and its subtasks, for good"
forget
scenario "$SYNC_OK"
ST=$(run delete 6X7rM8997g3RQmvh)
check "delete is one item_delete of the task, to the Sync endpoint, the token as every request carries it" \
    "0|1|POST|/api/v1/sync|item_delete|{\"id\":\"6X7rM8997g3RQmvh\"}|Bearer $TOKEN" \
    "$ST|$(asked)|$(first .method)|$(first .path)|$(command .type)|$(command '.args | tojson')|$(first '.headers.authorization')"
check "  and prints the envelope, ok" '{"ok":true}' "$(cat "$WORK/out")"
for c in "404|http 404" "401|unauthorised" "403|unauthorised"; do
    scenario "$(answer 'POST /api/v1/sync' "${c%%|*}" '{"error": "no"}')"
    ST=$(run delete 6X7rM8997g3RQmvh)
    check "a ${c%%|*} exits 1 and says so" "1|false|could not delete the task: ${c#*|}|1" \
        "$ST|$(out .ok)|$(out .error)|$(asked)"
    check "  with the token nowhere" " nowhere" "$(leaked)"
done
scenario '{"POST /api/v1/sync": [{"status": 200, "body": {"sync_token": "x"}}]}'
ST=$(run delete 6X7rM8997g3RQmvh)
check "an answer that says nothing of the command keeps it, queued" "0|true|true|1" \
    "$ST|$(out .ok)|$(out .queued)|$(jq length "$KEPT/queue.json")"
forget
scenario '{"POST /api/v1/sync": [{"status": 429, "headers": {"Retry-After": "0"}}, {"status": 200, "sync": {}}]}'
ST=$(run delete 6X7rM8997g3RQmvh)
check "a delete refused with 429 is sent again, once" "0|true|2|POST POST" \
    "$ST|$(out .ok)|$(asked)|$(jq -r -s 'map(.method) | join(" ")' "$WORK/requests.jsonl")"
for id in "" "../projects" "6X7/close" "6X7?query=x"; do
    # Unquoted on purpose, so that "" is no id at all.
    # shellcheck disable=SC2086
    ST=$(run delete $id)
    check "delete '$id': refused, nothing sent" "1|false|delete needs a task id|0" \
        "$ST|$(out .ok)|$(out .error)|$(asked)"
done
check "  and no view is kept" "" "$(find "$KEPT" -name '*.json' ! -name queue.json -printf '%f\n')"
forget

echo
echo "JAYOS_TODOIST_API: this machine, or nothing"
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $THREE}")"
for value in "http://127.0.0.1:$PORT@127.0.0.1:$PORT/api/v1" "https://127.0.0.1:$PORT/api/v1" \
             "http://example.invalid:$PORT/api/v1" "http://127.0.0.1/api/v1"; do
    API_SAVED=$API
    API=$value
    ST=$(run status)
    API=$API_SAVED
    check "$value: unreachable, and nothing sent" "0|unreachable|0" "$ST|$(out .error)|$(asked)"
    check "  saying so on stderr" "1" "$(grep -c 'nothing is sent' "$WORK/err")"
done
API_SAVED=$API
API="http://localhost:$PORT/api/v1/"
ST=$(run status)
API=$API_SAVED
check "localhost, with a slash at the end, is this machine" "0|3|1" "$ST|$(out .count)|$(asked)"

echo
SKIPPED=""
(( SKIP > 0 )) && SKIPPED=", $SKIP not exercised"
if (( FAIL > 0 )); then
    printf '  \033[31m%d passed, %d failed%s\033[0m\n' "$PASS" "$FAIL" "$SKIPPED"
    exit 1
fi
printf '  \033[32m%d passed%s\033[0m\n' "$PASS" "$SKIPPED"
exit 0
