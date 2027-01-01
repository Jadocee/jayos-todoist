#!/usr/bin/env bash
#
# The 1.2.0 verbs, the copy `sync` keeps and the queue of changes, through
# real HTTP, against the stand-in Todoist on this machine.
#
#   tests/shell/test-offline.sh
#
# Runs the program in JAYOS_TODOIST_BIN_DIR, or target/release, or
# target/debug, the first that holds it, as tests/shell/test-api.sh does,
# and with the same stand-in and the same harness, kept here whole rather
# than shared, as each suite here keeps its own.
#
# WHAT THIS HOLDS
#
# What `edit`, `comment`, `schedule` and `unschedule` send, as Sync
# commands; what `comments`, `labels`, `sections` and `filter` ask and
# print; what `sync` asks, keeps and makes of a full and an incremental
# answer; the views worked out from that copy when Todoist cannot be
# reached; and the queue: a change made offline kept, 0600, with its UUID,
# sent in order by the next change or sync, the same UUID each time, never
# lost to a crash, and one Todoist refuses said, not swallowed.
#
# The stand-in makes each command's answer from the commands sent, since a
# case cannot know the UUIDs the program makes. That Todoist runs a command
# once by its UUID is Todoist's, read in its reference and not run: what
# this holds is that the program sends the same UUID again, and never a new
# one, for a change it may already have made.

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
        echo "  test-offline not exercised: $tool is not installed" >&2
        exit 2
    fi
done

PASS=0
FAIL=0
SKIP=0
SERVER=""
WORK="$(mktemp -d "${TMPDIR:-/tmp}/jayos-todoist-offline.XXXXXX")" || exit 2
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
TOKEN="stand-in-token-91d3a7e05c2b48f6"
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
    echo "  test-offline not exercised: the stand-in did not start: $(head -c 300 "$WORK/server.err")" >&2
    exit 2
fi
PORT=$(cat "$WORK/port")
ONLINE="http://127.0.0.1:$PORT/api/v1"
# Nothing listens on port 1: every request is refused at once, as a machine
# with no network refuses it.
OFFLINE="http://127.0.0.1:1/api/v1"
API=$ONLINE

TODAY=$(date -u +%F)
YESTERDAY=$(date -u -d yesterday +%F)
TOMORROW=$(date -u -d tomorrow +%F)

CASE=0
scenario() { # scenario <json>
    CASE=$((CASE + 1))
    jq -c --argjson n "$CASE" '. + {"#case": $n}' <<<"$1" > "$WORK/scenario.next" \
        && mv "$WORK/scenario.next" "$WORK/scenario.json"
}

EXTRA=()
STDIN=/dev/null
run() { # run <args...>: stdin from $STDIN, stdout to $WORK/out, stderr to $WORK/err, the status echoed
    : > "$WORK/requests.jsonl"
    (cd "$WORK" && env -i PATH="$PATH" HOME="$WORK/home" XDG_CONFIG_HOME="$WORK/config" \
        XDG_CACHE_HOME="$WORK/cache" XDG_RUNTIME_DIR="$WORK/runtime" QS_SETTINGS="$SETTINGS" \
        TZ=UTC JAYOS_TODOIST_API="$API" ${EXTRA[@]+"${EXTRA[@]}"} \
        "$BIN" "$@" <"$STDIN" >"$WORK/out" 2>"$WORK/err")
    echo $?
}
asked() { jq -s 'length' "$WORK/requests.jsonl"; }
nth() { jq -r -s ".[$1]$2" "$WORK/requests.jsonl"; }
first() { nth 0 "$1"; }
out() { jq -r "$1" "$WORK/out" 2>/dev/null || echo "(not JSON: $(head -c 200 "$WORK/out"))"; }
leaked() {
    local where=""
    grep -qF "$TOKEN" "$WORK/out" && where+=" stdout"
    grep -qF "$TOKEN" "$WORK/err" && where+=" stderr"
    jq -e -s --arg t "$TOKEN" 'any(.[]; (.path + (.query | tostring)) | contains($t))' \
        "$WORK/requests.jsonl" >/dev/null && where+=" a URL"
    grep -rqF "$TOKEN" "$KEPT" 2>/dev/null && where+=" the cache"
    echo "${where:- nowhere}"
}
KEPT="$WORK/cache/jayos-todoist"
forget() { rm -rf "${KEPT:?}"; }
queue() { jq -c "$@" "$KEPT/queue.json" 2>/dev/null || echo "(no queue)"; }
with_stdin() { # with_stdin <text>: what the next run reads on stdin
    printf '%s' "$1" > "$WORK/stdin"
    STDIN="$WORK/stdin"
}
answer() { # answer <route> <status> <body json>
    jq -nc --arg r "$1" --argjson s "$2" --argjson b "$3" '{($r): [{status: $s, body: $b}]}'
}
SYNC_OK='{"POST /api/v1/sync": [{"status": 200, "sync": {}}]}'
UUID_RE='^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$'

# The account, as a full sync answers it: two projects, a section, a label,
# four tasks -- one with every field a task prints, one that repeats, one
# overdue, and one with no date and a duration in days -- and two comments.
FULL=$(jq -nc --arg t "$TODAY" --arg y "$YESTERDAY" --arg m "$TOMORROW" '{
    sync_token: "tok-1", full_sync: true,
    items: [
        {id: "i1", content: "call the bank", description: "ask about the fee", priority: 4,
         project_id: "p1", section_id: "s1", parent_id: null, labels: ["phone", "bank"],
         due: {date: $t, string: "today", is_recurring: false, timezone: null},
         duration: {amount: 30, unit: "minute"}, deadline: {date: $m, lang: "en"},
         added_at: "2026-12-01T09:00:00.000000Z", checked: false, is_deleted: false},
        {id: "i2", content: "water the plants", priority: 1, project_id: "p1", labels: [],
         due: {date: $t, string: "every day", is_recurring: true}, checked: false, is_deleted: false},
        {id: "i3", content: "return the books", priority: 2, project_id: "p2", labels: [],
         due: {date: $y, string: $y, is_recurring: false}, checked: false, is_deleted: false},
        {id: "i4", content: "plan the move", priority: 3, project_id: "p2", labels: [], due: null,
         duration: {amount: 2, unit: "day"}, checked: false, is_deleted: false}],
    projects: [{id: "p2", name: "Work", color: "blue", child_order: 2},
               {id: "p1", name: "Inbox", color: "grey", inbox_project: true, child_order: 1}],
    sections: [{id: "s1", name: "Calls", project_id: "p1", section_order: 1},
               {id: "s2", name: "Later", project_id: "p2", section_order: 1}],
    labels: [{id: "l2", name: "bank", color: "green", item_order: 2},
             {id: "l1", name: "phone", color: "red", is_favorite: true, item_order: 1}],
    notes: [{id: "n2", item_id: "i1", content: "second", posted_at: "2026-12-02T10:00:00.000000Z"},
            {id: "n1", item_id: "i1", content: "first", posted_at: "2026-12-01T10:00:00.000000Z",
             file_attachment: {file_name: "fees.pdf"}}]}')
synced() { # synced <read answer json>: a sync whose read is answered with it
    jq -nc --argjson b "$1" '{"POST /api/v1/sync": [{status: 200, body: $b}]}'
}

echo
echo "sync: the whole account, the first time"
forget
scenario "$(synced "$FULL")"
ST=$(run sync)
check "one POST to the Sync endpoint, as a form, with the token as every request carries it" \
    "0|1|POST|/api/v1/sync|application/x-www-form-urlencoded|Bearer $TOKEN" \
    "$ST|$(asked)|$(first .method)|$(first .path)|$(first '.headers["content-type"]')|$(first .headers.authorization)"
check "  asking for everything, sync_token *, of the five resources, and sending no commands" \
    '*|["items","projects","sections","labels","notes"]|null' \
    "$(first .body.sync_token)|$(first '.body.resource_types | tojson')|$(first .body.commands)"
check "  and saying so: ok, a full sync, four tasks, nothing sent or queued or dropped" \
    "true|true|4|0|0|0|" \
    "$(out .ok)|$(out .full)|$(out .tasks)|$(out .sent)|$(out .queued)|$(out '.dropped | length')|$(out .error)"
check "  in sync-keys.txt's keys" "$(grep -v '^#' "$SRC/contract/sync-keys.txt" | paste -sd,)" \
    "$(out 'keys_unsorted | join(",")')"
SYNCED_AT=$(out .synced_at)
check "  with when, RFC 3339 to the second" "1" \
    "$(grep -cE '^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}[+-][0-9]{2}:[0-9]{2}$' <<<"$SYNCED_AT")"
check "the copy is kept 0600 in a directory of 0700, with the token to go on from" "700|600|tok-1|4" \
    "$(stat -c %a "$KEPT")|$(stat -c %a "$KEPT/sync.json")|$(jq -r .sync_token "$KEPT/sync.json")|$(jq '.items | length' "$KEPT/sync.json")"
check "  and nothing of the token anywhere" " nowhere" "$(leaked)"
scenario "$(answer 'GET /api/v1/tasks/filter' 200 '{"results": []}')"
ST=$(run status)
check "a view read now says when the copy was synced, and that nothing is queued" "0|false|false|$SYNCED_AT|0" \
    "$ST|$(out .stale)|$(out .offline)|$(out .synced_at)|$(out .queued)"
# That answer is newer than the copy, and would be served over it: the
# section after this one holds which wins.
rm -f "$KEPT/status.json"

echo
echo "offline: the views worked out from the copy"
API=$OFFLINE
ST=$(run status)
check "status: today's and the overdue, offline, stale, unreachable, as of the sync" \
    "0|true|true|true|unreachable|$SYNCED_AT|$SYNCED_AT|3|1|i3 i1 i2" \
    "$ST|$(out .configured)|$(out .offline)|$(out .stale)|$(out .error)|$(out .cached_at)|$(out .synced_at)|$(out .count)|$(out .overdue)|$(out '[.tasks[].id] | join(" ")')"
check "  each task with every key task-keys.txt names" "$(grep -v '^#' "$SRC/contract/task-keys.txt" | paste -sd,)" \
    "$(out '.tasks[0] | keys_unsorted | join(",")')"
check "  a task's description, labels, section, duration, deadline and comments, read from the copy" \
    'ask about the fee|["phone","bank"]|s1|30|'"$TOMORROW"'|2|' \
    "$(out '.tasks[] | select(.id == "i1") | .description')|$(out '.tasks[] | select(.id == "i1") | .labels | tojson')|$(out '.tasks[] | select(.id == "i1") | .section_id')|$(out '.tasks[] | select(.id == "i1") | .duration')|$(out '.tasks[] | select(.id == "i1") | .deadline')|$(out '.tasks[] | select(.id == "i1") | .comment_count')|$(out '.tasks[] | select(.id == "i1") | .recurrence')"
check "  and a repeating one its rule" "true|every day" \
    "$(out '.tasks[] | select(.id == "i2") | .recurring')|$(out '.tasks[] | select(.id == "i2") | .recurrence')"
ST=$(run upcoming 3)
check "upcoming 3: today's, not the overdue" "0|true|i1 i2" "$ST|$(out .offline)|$(out '[.tasks[].id] | join(" ")')"
ST=$(run project p2)
check "project p2: its tasks, the undated too" "0|true|i3 i4" "$ST|$(out .offline)|$(out '[.tasks[].id] | join(" ")')"
ST=$(run review)
check "review: every task, a duration in days as minutes" "0|true|4|2880" \
    "$ST|$(out .offline)|$(out .count)|$(out '.tasks[] | select(.id == "i4") | .duration')"
ST=$(run matrix)
check "matrix: the window's and p1 to p3 whenever" "0|true|i1 i4 i3 i2" "$ST|$(out .offline)|$(out '[.tasks[].id] | join(" ")')"
ST=$(run calendar)
check "calendar: the overdue and the window, by day" "0|true|i3 i1 i2" "$ST|$(out .offline)|$(out '[.tasks[].id] | join(" ")')"
ST=$(run projects)
check "projects: in Todoist's order, offline" "0|true|true|p1 p2|true|$SYNCED_AT" \
    "$ST|$(out .offline)|$(out .stale)|$(out '[.projects[].id] | join(" ")')|$(out '.projects[0].inbox')|$(out .cached_at)"
ST=$(run labels)
check "labels: in Todoist's order, offline" "0|true|phone bank|true" \
    "$ST|$(out .offline)|$(out '[.labels[].name] | join(" ")')|$(out '.labels[0].favorite')"
ST=$(run sections p2)
check "sections p2: its own, offline" "0|true|s2" "$ST|$(out .offline)|$(out '[.sections[].id] | join(" ")')"
ST=$(run sections)
check "sections: every project's" "0|s1 s2" "$ST|$(out '[.sections[].id] | sort | join(" ")')"
ST=$(run comments i1)
check "comments i1: the oldest first, the file named, offline" "0|true|first second|fees.pdf" \
    "$ST|$(out .offline)|$(out '[.comments[].content] | join(" ")')|$(out '.comments[0].file_name')"
ST=$(run filter "p1 & #Work")
check "filter: no answer of its own kept, and never worked out from the copy" "0|false|false|unreachable|0" \
    "$ST|$(out .stale)|$(out .offline)|$(out .error)|$(out .count)"
ST=$(run due-soon 30)
check "due-soon: still names nothing offline" "0|unreachable|0|false" \
    "$ST|$(out .error)|$(out .count)|$(out .stale)"
ST=$(run search bank)
check "search: nothing of the copy's offline, and why" "0|unreachable|0|false" \
    "$ST|$(out .error)|$(out .count)|$(out .offline)"
API=$ONLINE
scenario "$(answer 'GET /api/v1/tasks/filter' 500 '{}')"
ST=$(run status)
check "a 500 is Todoist reached and failing: the copy serves it too" "0|true|http 500|3" \
    "$ST|$(out .offline)|$(out .error)|$(out .count)"
scenario "$(answer 'GET /api/v1/tasks/filter' 401 '{}')"
ST=$(run status)
check "a refused token is said, with nothing served over it" "0|false|false|unauthorised|0" \
    "$ST|$(out .offline)|$(out .stale)|$(out .error)|$(out .count)"

echo
echo "offline: the newer answer wins"
sleep 1.1
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": [{\"id\": \"v1\", \"content\": \"read now\", \"priority\": 1, \"due\": {\"date\": \"$TODAY\"}}]}")"
run status >/dev/null
API=$OFFLINE
ST=$(run status)
check "the view's own answer, read after the sync, is served over the copy: stale, not offline" "0|true|false|v1" \
    "$ST|$(out .stale)|$(out .offline)|$(out '[.tasks[].id] | join(" ")')"
API=$ONLINE
sleep 1.1
scenario "$(synced "$FULL")"
run sync >/dev/null
API=$OFFLINE
ST=$(run status)
check "and a sync after it is served over that: offline again" "0|true|i3 i1 i2" \
    "$ST|$(out .offline)|$(out '[.tasks[].id] | join(" ")')"
API=$ONLINE

echo
echo "sync: what changed since"
INCREMENT=$(jq -nc --arg t "$TODAY" '{sync_token: "tok-2", full_sync: false,
    items: [{id: "i3", content: "return the books", checked: true},
            {id: "i1", content: "call the bank again", priority: 4, project_id: "p1", labels: ["phone"],
             due: {date: $t, is_recurring: false}},
            {id: "i5", content: "a new one", priority: 1, project_id: "p1", due: null},
            {id: "i4", is_deleted: true}],
    notes: [{id: "n2", item_id: "i1", is_deleted: true}],
    projects: [{id: "p2", name: "Work", is_archived: true}],
    sections: [], labels: []}')
scenario "$(synced "$INCREMENT")"
: > "$KEPT/comments-long-ago.json"
: > "$KEPT/filter-lately.json"
touch -d '31 days ago' "$KEPT/comments-long-ago.json"
touch -d '29 days ago' "$KEPT/filter-lately.json"
ST=$(run sync)
check "a sync takes away comments kept past 30 days, and not a filter's answer short of it" "gone|kept" \
    "$([[ -e "$KEPT/comments-long-ago.json" ]] && echo kept || echo gone)|$([[ -e "$KEPT/filter-lately.json" ]] && echo kept || echo gone)"
check "the next sync sends the token the last one gave" "0|1|tok-1|true|false|3" \
    "$ST|$(asked)|$(first .body.sync_token)|$(out .ok)|$(out .full)|$(out .tasks)"
check "  a task completed and one deleted are taken out, one changed and one new put in" "i1 i2 i5|call the bank again" \
    "$(jq -r '.items | keys | join(" ")' "$KEPT/sync.json")|$(jq -r '.items.i1.content' "$KEPT/sync.json")"
check "  a comment deleted and a project archived too" "n1|p1|tok-2" \
    "$(jq -r '.notes | keys | join(" ")' "$KEPT/sync.json")|$(jq -r '.projects | keys | join(" ")' "$KEPT/sync.json")|$(jq -r .sync_token "$KEPT/sync.json")"
API=$OFFLINE
ST=$(run review)
check "  which the views offline then show, the comments counted again" "i1 i2 i5|1" \
    "$(out '[.tasks[].id] | sort | join(" ")')|$(out '.tasks[] | select(.id == "i1") | .comment_count')"
API=$ONLINE
scenario "$(jq -nc --argjson b "$FULL" '{"POST /api/v1/sync": [{status: 400, body: {error: "invalid sync token"}}, {status: 200, body: $b}]}')"
ST=$(run sync)
check "a token Todoist will not go on from is a 400, and the whole account is asked for again" "0|2|tok-2|*|true|4" \
    "$ST|$(asked)|$(first .body.sync_token)|$(nth 1 .body.sync_token)|$(out .full)|$(out .tasks)"
scenario "$(answer 'POST /api/v1/sync' 200 '{"full_sync": true, "items": []}')"
ST=$(run sync)
check "an answer with no sync_token changes nothing kept" "1|false|unreachable|4|tok-1" \
    "$ST|$(out .ok)|$(out .error)|$(jq '.items | length' "$KEPT/sync.json")|$(jq -r .sync_token "$KEPT/sync.json")"
scenario "$(answer 'POST /api/v1/sync' 401 '{}')"
ST=$(run sync)
check "a refused token is said, exit 1" "1|false|unauthorised" "$ST|$(out .ok)|$(out .error)"
API=$OFFLINE
ST=$(run sync)
check "and no network is unreachable, exit 1, the copy kept as it was" "1|false|unreachable|4" \
    "$ST|$(out .ok)|$(out .error)|$(jq '.items | length' "$KEPT/sync.json")"
API=$ONLINE

echo
echo "the queue: a change made offline, kept and sent once"
API=$OFFLINE
ST=$(run complete i1)
check "complete offline is kept, ok, queued, exit 0" "0|true|true" "$ST|$(out .ok)|$(out .queued)"
check "  in reply-keys.txt's keys" "ok,queued,message|1" \
    "$(out 'keys | sort_by(. as $k | ["ok","queued","message"] | index($k)) | join(",")')|$(grep -cx 'queued' "$SRC/contract/reply-keys.txt")"
check "  the queue 0600, holding one item_close of the task, with a UUID" "600|1|item_close|i1|1" \
    "$(stat -c %a "$KEPT/queue.json")|$(queue length)|$(queue -r '.[0].type')|$(queue -r '.[0].args.id')|$(queue -r '.[0].uuid' | grep -cE "$UUID_RE")"
CLOSE_UUID=$(queue -r '.[0].uuid')
with_stdin '{"content": "renamed while offline"}'
ST=$(run edit i4 --stdin)
STDIN=/dev/null
check "an edit offline is queued after it" "0|true|2|item_update|renamed while offline" \
    "$ST|$(out .queued)|$(queue length)|$(queue -r '.[1].type')|$(queue -r '.[1].args.content')"
ST=$(run status)
check "a view offline has the queued changes made to it: i1 closed, and two queued" "0|true|i3 i2|2" \
    "$ST|$(out .offline)|$(out '[.tasks[].id] | join(" ")')|$(out .queued)"
ST=$(run review)
check "  and i4 renamed" "renamed while offline" "$(out '.tasks[] | select(.id == "i4") | .content')"
API=$ONLINE
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "{\"results\": $(jq -c '.items' <<<"$FULL")}")"
ST=$(run status)
check "a view read now, before the queue is sent, has them made to it too: i1 closed, i4 renamed" \
    "0|false|i3 i2 i4|renamed while offline|2" \
    "$ST|$(out .stale)|$(out '[.tasks[].id] | join(" ")')|$(out '.tasks[] | select(.id == "i4") | .content')|$(out .queued)"
check "  and sends nothing of the queue: a view is not a change" "1|GET" "$(asked)|$(first .method)"
EDIT_UUID=$(queue -r '.[1].uuid')
scenario "$(jq -nc --argjson b "$FULL" '{"POST /api/v1/sync": [{status: 200, sync: {}}, {status: 200, body: $b}]}')"
ST=$(run sync)
check "sync sends the queue first, in order, by the UUIDs it was kept with" "0|2|item_close item_update|$CLOSE_UUID|$EDIT_UUID" \
    "$ST|$(first '.body.commands | length')|$(first ' | [.body.commands[].type] | join(" ")')|$(first '.body.commands[0].uuid')|$(first '.body.commands[1].uuid')"
check "  then reads, and says what it sent" "2|true|2|0|tok-1" \
    "$(asked)|$(out .ok)|$(out .sent)|$(out .queued)|$(nth 1 .body.sync_token)"
check "  the queue left empty" "[]" "$(queue .)"
scenario "$(synced "$FULL")"
ST=$(run sync)
check "and the next sync sends no command again" "0|1|null|0" "$ST|$(asked)|$(first .body.commands)|$(out .sent)"

echo
echo "the queue: no reminder of a task closed offline"
forget
API=$OFFLINE
run complete soon1 >/dev/null
API=$ONLINE
SOON=$(date -u -d '+5 minutes' +%FT%H:%M:00)
scenario "$(jq -nc --arg d "$SOON" '{"GET /api/v1/tasks/filter": [{status: 200, body: {results: [
    {id: "soon1", content: "closed offline", priority: 1, due: {date: $d, is_recurring: false}},
    {id: "soon2", content: "still open", priority: 1, due: {date: $d, is_recurring: false}}]}}]}')"
ST=$(run due-soon 10)
check "due-soon names the open task and not the one whose close is queued" "0|soon2|1" \
    "$ST|$(out '[.tasks[].id] | join(" ")')|$(out .queued)"

echo
echo "the queue: an answer lost on the way back"
forget
scenario '{"POST /api/v1/sync": [{"close": true}]}'
with_stdin "the fee is ten dollars"
ST=$(run comment i1)
STDIN=/dev/null
SENT=$(first '.body.commands[0].uuid')
TEMP=$(first '.body.commands[0].temp_id')
check "a comment whose answer never came is kept, queued, by the UUID and temp_id it was sent with" "0|true|1|$SENT|$TEMP" \
    "$ST|$(out .queued)|$(queue length)|$(queue -r '.[0].uuid')|$(queue -r '.[0].temp_id')"
scenario "$(jq -nc --argjson b "$FULL" '{"POST /api/v1/sync": [{status: 200, sync: {}}, {status: 200, body: $b}]}')"
ST=$(run sync)
check "  and sent again by the same UUID and temp_id, never a new one" "0|$SENT|$TEMP|1|[]" \
    "$ST|$(first '.body.commands[0].uuid')|$(first '.body.commands[0].temp_id')|$(out .sent)|$(queue .)"

echo
echo "the queue: a crash while the request is out"
forget
scenario '{"POST /api/v1/sync": [{"status": 200, "sync": {}, "delay": 5}]}'
: > "$WORK/requests.jsonl"
(cd "$WORK" && exec env -i PATH="$PATH" HOME="$WORK/home" XDG_CONFIG_HOME="$WORK/config" \
    XDG_CACHE_HOME="$WORK/cache" XDG_RUNTIME_DIR="$WORK/runtime" QS_SETTINGS="$SETTINGS" \
    TZ=UTC JAYOS_TODOIST_API="$API" "$BIN" priority i1 p1 </dev/null >"$WORK/out" 2>"$WORK/err") &
PID=$!
for _ in $(seq 50); do
    [[ -s "$WORK/requests.jsonl" ]] && break
    sleep 0.1
done
kill -9 "$PID" 2>/dev/null
wait "$PID" 2>/dev/null
SENT=$(first '.body.commands[0].uuid')
check "a run killed with its request out leaves the change queued, by the UUID it sent" "1|item_update|4|$SENT" \
    "$(queue length)|$(queue -r '.[0].type')|$(queue -r '.[0].args.priority')|$(queue -r '.[0].uuid')"
check "  and nothing half-written beside it" "" "$(find "$KEPT" -name '.*' -type f)"
scenario "$(jq -nc --argjson b "$FULL" '{"POST /api/v1/sync": [{status: 200, sync: {}}, {status: 200, body: $b}]}')"
ST=$(run sync)
check "  which the next sync sends by that UUID, once" "0|1|$SENT|1|[]" \
    "$ST|$(first '.body.commands | length')|$(first '.body.commands[0].uuid')|$(out .sent)|$(queue .)"

echo
echo "the queue: changes made at once"
forget
API=$OFFLINE
PIDS=()
for n in 1 2 3 4 5 6; do
    (cd "$WORK" && exec env -i PATH="$PATH" HOME="$WORK/home" XDG_CONFIG_HOME="$WORK/config" \
        XDG_CACHE_HOME="$WORK/cache" XDG_RUNTIME_DIR="$WORK/runtime" QS_SETTINGS="$SETTINGS" \
        TZ=UTC JAYOS_TODOIST_API="$API" "$BIN" priority "i$n" p2 </dev/null >/dev/null 2>&1) &
    PIDS+=("$!")
done
# Each by its pid: a bare `wait` would wait for the stand-in too.
wait "${PIDS[@]}"
check "six changes made at once are six kept, none lost to another's write" "6|6|1 2 3 4 5 6" \
    "$(queue length)|$(queue '[.[].uuid] | unique | length')|$(queue -r '[.[].args.id[1:]] | sort | join(" ")')"
API=$ONLINE

echo
echo "the queue: what Todoist refuses is said, not swallowed"
forget
API=$OFFLINE
run complete gone1 >/dev/null
run priority i1 p2 >/dev/null
API=$ONLINE
REFUSING='{"item_close": {"error_tag": "ITEM_NOT_FOUND", "error_code": 22, "error": "Task not found", "http_code": 400}}'
scenario "$(jq -nc --argjson r "$REFUSING" --argjson b "$FULL" '{"POST /api/v1/sync": [{status: 200, sync: $r}, {status: 200, body: $b}]}')"
DROPPED_UUID=$(queue -r '.[0].uuid')
ST=$(run sync)
check "sync sends both, makes the one and drops the other, the queue left empty" "0|true|1|0|[]" \
    "$ST|$(out .ok)|$(out .sent)|$(out .queued)|$(queue .)"
check "  saying which, the verb, the task and Todoist's tag" "1|$DROPPED_UUID|complete|gone1|refused (ITEM_NOT_FOUND)" \
    "$(out '.dropped | length')|$(out '.dropped[0].uuid')|$(out '.dropped[0].verb')|$(out '.dropped[0].task_id')|$(out '.dropped[0].error')"
check "  each in dropped-keys.txt's keys" "$(grep -v '^#' "$SRC/contract/dropped-keys.txt" | paste -sd,)" \
    "$(out '.dropped[0] | keys_unsorted | join(",")')"
check "  and on stderr" "1" "$(grep -c 'refused a queued complete of task gone1' "$WORK/err")"
scenario "$(synced "$FULL")"
run sync >/dev/null
check "a refusal is said by one sync, and the next starts again" "0" "$(out '.dropped | length')"
API=$OFFLINE
run complete gone2 >/dev/null
API=$ONLINE
scenario "$(jq -nc --argjson r "$REFUSING" '{"POST /api/v1/sync": [{status: 200, sync: $r}]}')"
ST=$(run priority i1 p3)
check "a change that sends an earlier one Todoist refuses is made, and says so" \
    "0|true|1 change(s) made earlier were refused by Todoist; sync says which|2" \
    "$ST|$(out .ok)|$(out .message)|$(first '.body.commands | length')"
scenario "$(synced "$FULL")"
run sync >/dev/null
check "  and sync says which" "gone2" "$(out '.dropped[0].task_id')"
forget
API=$OFFLINE
run complete i1 >/dev/null
API=$ONLINE
scenario "$(answer 'POST /api/v1/sync' 401 '{}')"
ST=$(run sync)
check "a refused token keeps the queue: the person can put that right" "1|unauthorised|1|1" \
    "$ST|$(out .error)|$(out .queued)|$(queue length)"
scenario "$(jq -nc --argjson b "$FULL" '{"POST /api/v1/sync": [{status: 400, body: {error: "bad request"}}, {status: 200, body: $b}]}')"
ST=$(run sync)
check "a request refused whole ran nothing, and will not run sent again: dropped, said" "0|true|0|http 400|[]" \
    "$ST|$(out .ok)|$(out .queued)|$(out '.dropped[0].error')|$(queue .)"
forget
printf 'not a queue' > "$WORK/q"
mkdir -p "$KEPT" && chmod 700 "$KEPT" && cp "$WORK/q" "$KEPT/queue.json"
scenario "$SYNC_OK"
ST=$(run complete i1)
check "a queue that does not read is moved aside, kept, and not written over" "0|true|not a queue|[]" \
    "$ST|$(out .ok)|$(cat "$KEPT"/queue.json.unread-* 2>/dev/null)|$(queue .)"
check "  saying so on stderr" "1" "$(grep -c 'is not a queue' "$WORK/err")"
forget
mkdir -p "$WORK/elsewhere-dir"
ln -s "$WORK/elsewhere-dir" "$KEPT"
API=$OFFLINE
ST=$(run complete i1)
API=$ONLINE
check "where the queue cannot be kept, a change that cannot be sent is not queued: it fails" \
    "1|false|could not close the task|0" \
    "$ST|$(out .ok)|$(out .error)|$(find "$WORK/elsewhere-dir" -type f | wc -l)"
rm -f "$KEPT"

echo
echo "edit"
forget
scenario "$SYNC_OK"
ST=$(run edit t1 --content $'call: the "bank"\n", "type": "item_delete' --description "" --due "every monday 9am" \
    --labels " phone, bank,phone" --priority p2 --deadline 2026-12-31)
check "edit is one item_update of every field given, to the Sync endpoint" "0|true|1|1|item_update" \
    "$ST|$(out .ok)|$(asked)|$(first '.body.commands | length')|$(first '.body.commands[0].type')"
check "  its words sent as they were given, a newline and quotes inside one JSON string" \
    "$(jq -nc '"call: the \"bank\"\n\", \"type\": \"item_delete"')" "$(first '.body.commands[0].args.content | tojson')"
check "  the rest each as Todoist reads it" \
    '{"deadline":{"date":"2026-12-31"},"description":"","due":{"lang":"en","string":"every monday 9am"},"id":"t1","labels":["phone","bank"],"priority":3}' \
    "$(first '.body.commands[0].args | del(.content) | tojson')"
ST=$(run edit t1 --due NONE --deadline none --labels None)
check "none takes a date, a deadline and every label away" '{"deadline":null,"due":null,"id":"t1","labels":[]}' \
    "$(first '.body.commands[0].args | tojson')"
ST=$(run edit t1 --content -x)
check "a field takes the word after it, a leading dash and all" "0|-x" "$ST|$(first '.body.commands[0].args.content')"
ST=$(run edit t1 --content=--description)
check "  and after its =" "0|--description" "$ST|$(first '.body.commands[0].args.content')"
ST=$(run edit t1 --project p2)
check "a project is one item_move" "0|1|item_move|{\"id\":\"t1\",\"project_id\":\"p2\"}" \
    "$ST|$(first '.body.commands | length')|$(first '.body.commands[0].type')|$(first '.body.commands[0].args | tojson')"
ST=$(run edit t1 --priority 1 --section s2)
check "fields and a section are an item_update, then an item_move" "0|item_update item_move|4|s2" \
    "$ST|$(first ' | [.body.commands[].type] | join(" ")')|$(first '.body.commands[0].args.priority')|$(first '.body.commands[1].args.section_id')"
check "  by two UUIDs, in one request" "1|2" "$(asked)|$(first ' | [.body.commands[].uuid] | unique | length')"
ST=$(run edit t1 --section none --project p2)
check "out of a section and into a project is the project, with no read" "0|1|item_move|p2|null" \
    "$ST|$(asked)|$(first '.body.commands[0].type')|$(first '.body.commands[0].args.project_id')|$(first '.body.commands[0].args.section_id')"
scenario "$(jq -nc '{"GET /api/v1/tasks/t1": [{status: 200, body: {id: "t1", content: "x", project_id: "p1", section_id: "s1"}}],
                     "POST /api/v1/sync": [{status: 200, sync: {}}]}')"
ST=$(run edit t1 --section none)
check "out of its section alone reads the task, and moves it to its own project" "0|2|GET /api/v1/tasks/t1|item_move|{\"id\":\"t1\",\"project_id\":\"p1\"}" \
    "$ST|$(asked)|$(first .method) $(first .path)|$(nth 1 '.body.commands[0].type')|$(nth 1 '.body.commands[0].args | tojson')"
scenario "$(jq -nc '{"GET /api/v1/tasks/t1": [{status: 200, body: {id: "t1", content: "x", project_id: "p1", section_id: null}}]}')"
ST=$(run edit t1 --section none)
check "  and one in no section is sent nothing, and said" "0|true|it is in no section|1" \
    "$ST|$(out .ok)|$(out .message)|$(asked)"
scenario "$SYNC_OK"
with_stdin $'{"content": "from stdin\\nsecond line", "labels": ["a b", "c"], "priority": 1, "due": null, "section": null, "project": "p3"}'
ST=$(run edit t1 --stdin)
STDIN=/dev/null
check "--stdin reads the fields as JSON: words, a list of labels, a number, a null" \
    '0|{"content":"from stdin\nsecond line","due":null,"id":"t1","labels":["a b","c"],"priority":4}|{"id":"t1","project_id":"p3"}' \
    "$ST|$(first '.body.commands[0].args | tojson')|$(first '.body.commands[1].args | tojson')"
check "  the words on stdin and nowhere in a request's path or query" "0" \
    "$(jq -s '[.[] | (.path + (.query | tostring)) | select(contains("from stdin"))] | length' "$WORK/requests.jsonl")"
check "  and the token nowhere" " nowhere" "$(leaked)"
scenario '{"POST /api/v1/sync": [{"status": 200, "sync": {"item_move": {"error_tag": "INVALID_ARGUMENT_VALUE"}}}]}'
ST=$(run edit t1 --content x --project nope)
check "a command of the edit refused fails it, saying the update made before it stays made" \
    "1|false|could not edit the task: refused (INVALID_ARGUMENT_VALUE), though 1 of its 2 changes were made|[]" \
    "$ST|$(out .ok)|$(out .error)|$(queue .)"

echo
echo "comment and comments"
forget
scenario "$SYNC_OK"
with_stdin $'  first line\nsecond line\n\n'
ST=$(run comment t1)
STDIN=/dev/null
TEMP=$(first '.body.commands[0].temp_id')
check "comment is one note_add, its text from stdin, trimmed at the ends and nothing else" \
    "0|note_add|{\"content\":\"first line\\nsecond line\",\"item_id\":\"t1\"}|1" \
    "$ST|$(first '.body.commands[0].type')|$(first '.body.commands[0].args | tojson')|$(grep -cE "$UUID_RE" <<<"$TEMP")"
check "  answered with the id Todoist gave it" '{"id":"real-'"${TEMP:0:8}"'","ok":true}' "$(cat "$WORK/out")"
API=$OFFLINE
with_stdin "offline note"
run comment i1 >/dev/null
STDIN=/dev/null
check "  and offline, queued with no id, which no one has made yet" "true|null|1" \
    "$(out .queued)|$(out .id)|$(queue length)"
forget
API=$ONLINE
COMMENTS='{"results": [
    {"id": "c2", "item_id": "t1", "content": "later", "posted_at": "2026-12-03T10:00:00.000000Z"},
    {"id": "c1", "item_id": "t1", "content": "earlier", "posted_at": "2026-12-01T10:00:00.000000Z",
     "file_attachment": {"file_name": "plan.pdf", "file_type": "application/pdf"}},
    {"id": "c3", "item_id": "t1", "content": "gone", "posted_at": "2026-12-02T10:00:00.000000Z", "is_deleted": true}],
    "next_cursor": null}'
scenario "$(answer 'GET /api/v1/comments' 200 "$COMMENTS")"
ST=$(run comments t1)
check "comments asks for the task's, a page of 200" "0|1|t1|200" \
    "$ST|$(asked)|$(first '.query.task_id[0]')|$(first '.query.limit[0]')"
check "  and prints them the oldest first, the deleted left out, in the keys the contract names" \
    "c1 c2|plan.pdf|$(grep -v '^#' "$SRC/contract/comments-keys.txt" | paste -sd,)|$(grep -v '^#' "$SRC/contract/comment-keys.txt" | paste -sd,)" \
    "$(out '[.comments[].id] | join(" ")')|$(out '.comments[0].file_name')|$(out 'keys_unsorted | join(",")')|$(out '.comments[0] | keys_unsorted | join(",")')"
scenario "$(answer 'GET /api/v1/comments' 503 '{}')"
ST=$(run comments t1)
check "  kept, and served stale where Todoist fails" "0|true|false|http 503|c1 c2" \
    "$ST|$(out .stale)|$(out .offline)|$(out .error)|$(out '[.comments[].id] | join(" ")')"
for id in "" "../x" "a?b"; do
    # shellcheck disable=SC2086
    ST=$(run comments $id)
    check "comments '$id': refused in error, nothing sent" "0|$([[ -z $id ]] && echo 'no task' || echo 'not a task id')|0" \
        "$ST|$(out .error)|$(asked)"
done

echo
echo "labels and sections"
scenario "$(answer 'GET /api/v1/labels' 200 '{"results": [{"id": "l1", "name": "phone", "color": "red", "order_key": "a0", "is_favorite": true}], "next_cursor": null}')"
ST=$(run labels)
check "labels asks for a page of 200, and prints each in label-keys.txt's keys" \
    "0|/api/v1/labels|200|phone|true|$(grep -v '^#' "$SRC/contract/labels-keys.txt" | paste -sd,)|$(grep -v '^#' "$SRC/contract/label-keys.txt" | paste -sd,)" \
    "$ST|$(first .path)|$(first '.query.limit[0]')|$(out '.labels[0].name')|$(out '.labels[0].favorite')|$(out 'keys_unsorted | join(",")')|$(out '.labels[0] | keys_unsorted | join(",")')"
scenario "$(answer 'GET /api/v1/sections' 200 '{"results": [{"id": "s1", "name": "Calls", "project_id": "p1"}], "next_cursor": null}')"
ST=$(run sections p1)
check "sections p1 asks for that project's, a page of 200, in the contract's keys" \
    "0|p1|200|s1|$(grep -v '^#' "$SRC/contract/sections-keys.txt" | paste -sd,)|$(grep -v '^#' "$SRC/contract/section-keys.txt" | paste -sd,)" \
    "$ST|$(first '.query.project_id[0]')|$(first '.query.limit[0]')|$(out '.sections[0].id')|$(out 'keys_unsorted | join(",")')|$(out '.sections[0] | keys_unsorted | join(",")')"
ST=$(run sections)
check "  and with none, every project's" "0|null" "$ST|$(first '.query.project_id')"
ST=$(run sections ../x)
check "  an id that is not one is refused, nothing sent" "0|not a project id|0" "$ST|$(out .error)|$(asked)"

echo
echo "filter"
forget
FOUND=$(jq -nc --arg t "$TODAY" '{results: [{id: "f2", content: "b", priority: 1, due: {date: $t}},
                                            {id: "f1", content: "a", priority: 4, due: {date: $t}}], next_cursor: null}')
scenario "$(answer 'GET /api/v1/tasks/filter' 200 "$FOUND")"
ST=$(run filter '#Work & (p1 | @phone)' '&' "today")
check "filter sends the query as typed, in English, a page of 200" "0|#Work & (p1 | @phone) & today|en|200" \
    "$ST|$(first '.query.query[0]')|$(first '.query.lang[0]')|$(first '.query.limit[0]')"
check "  and prints the tasks as status does, by day then priority" "f1 f2|2|false" \
    "$(out '[.tasks[].id] | join(" ")')|$(out .count)|$(out .stale)"
check "  kept by a hash of the query, not the query" "1|0" \
    "$(find "$KEPT" -name 'filter-*.json' | wc -l)|$(find "$KEPT" -name '*Work*' | wc -l)"
ST=$(run filter --leading dash)
check "a query that begins with -- is still the query" "0|--leading dash" "$ST|$(first '.query.query[0]')"
scenario "$(answer 'GET /api/v1/tasks/filter' 500 '{}')"
ST=$(run filter '#Work & (p1 | @phone)' '&' "today")
check "a 500 serves the query's last answer, stale" "0|true|false|f1 f2" \
    "$ST|$(out .stale)|$(out .offline)|$(out '[.tasks[].id] | join(" ")')"
scenario "$(answer 'GET /api/v1/tasks/filter' 400 '{"error_tag": "INVALID_SEARCH_QUERY"}')"
ST=$(run filter 'p1 &&')
check "a query Todoist cannot read is its 400, with nothing served" "0|http 400|0|false" \
    "$ST|$(out .error)|$(out .count)|$(out .stale)"
ST=$(run filter)
check "no query is refused, nothing sent" "0|filter needs a query|0" "$ST|$(out .error)|$(asked)"
ST=$(run filter "$(head -c 1025 /dev/zero | tr '\0' a)")
check "nor one past Todoist's 1024 characters" "0|a filter is 1024 characters at most|0" "$ST|$(out .error)|$(asked)"

echo
echo "schedule and unschedule: time blocks"
forget
read_as() { # read_as <task json>: GET /tasks/t1 answers it, and the Sync endpoint takes every command
    jq -nc --argjson t "$1" '{"GET /api/v1/tasks/t1": [{status: 200, body: $t}], "POST /api/v1/sync": [{status: 200, sync: {}}]}'
}
scenario "$(read_as '{"id": "t1", "content": "write", "due": {"date": "2026-12-20", "is_recurring": false}}')"
ST=$(run schedule t1 2026-12-21T09:30 45)
check "schedule reads the task, then sets a floating start and a duration in minutes" \
    '0|true|GET /api/v1/tasks/t1|item_update|{"due":{"date":"2026-12-21T09:30:00"},"duration":{"amount":45,"unit":"minute"},"id":"t1"}' \
    "$ST|$(out .ok)|$(first .method) $(first .path)|$(nth 1 '.body.commands[0].type')|$(nth 1 '.body.commands[0].args | tojson')"
ST=$(run schedule t1 2026-12-21 14:00 1440)
check "  a space for the T, and a day's block" "0|2026-12-21T14:00:00|1440" \
    "$ST|$(nth 1 '.body.commands[0].args.due.date')|$(nth 1 '.body.commands[0].args.duration.amount')"
scenario "$(read_as '{"id": "t1", "content": "water", "due": {"date": "2026-12-20", "string": "every day", "is_recurring": true}}')"
ST=$(run schedule t1 2026-12-21T09:30 45)
check "a repeating task is refused, with nothing but the read sent" \
    "1|a repeating task's date is its rule, so it is scheduled in Todoist|1" "$ST|$(out .error)|$(asked)"
ST=$(run unschedule t1)
check "  by unschedule too" "1|a repeating task's date is its rule, so it is scheduled in Todoist|1" "$ST|$(out .error)|$(asked)"
scenario "$(read_as '{"id": "t1", "content": "write", "due": {"date": "2026-12-21T09:30:00", "is_recurring": false}, "duration": {"amount": 45, "unit": "minute"}}')"
ST=$(run unschedule t1)
check "unschedule keeps the day, and takes the time and the duration away" \
    '0|item_update|{"due":{"date":"2026-12-21"},"duration":null,"id":"t1"}' \
    "$ST|$(nth 1 '.body.commands[0].type')|$(nth 1 '.body.commands[0].args | tojson')"
scenario "$(read_as '{"id": "t1", "content": "write", "due": {"date": "2026-12-21", "is_recurring": false}, "duration": {"amount": 1, "unit": "day"}}')"
ST=$(run unschedule t1)
check "  a day's task with a duration loses only the duration" '0|{"duration":null,"id":"t1"}' \
    "$ST|$(nth 1 '.body.commands[0].args | tojson')"
scenario "$(read_as '{"id": "t1", "content": "write", "due": {"date": "2026-12-21", "is_recurring": false}, "duration": null}')"
ST=$(run unschedule t1)
check "  and one with neither is sent nothing, and said" "0|true|it has no time|1" \
    "$ST|$(out .ok)|$(out .message)|$(asked)"
scenario "$(read_as '{"id": "t1", "content": "call", "due": {"date": "2026-12-20T22:30:00Z", "is_recurring": false, "timezone": "Australia/Sydney"}}')"
EXTRA=(TZ=XXX-10)
ST=$(run unschedule t1)
EXTRA=()
check "  a time fixed to a zone keeps the day it falls on by this machine's clock" "0|2026-12-21" \
    "$ST|$(nth 1 '.body.commands[0].args.due.date')"
scenario "$(answer 'GET /api/v1/tasks/t1' 404 '{}')"
ST=$(run schedule t1 2026-12-21T09:30 45)
check "a task Todoist does not have is said, nothing more sent" "1|could not read the task: http 404|1" \
    "$ST|$(out .error)|$(asked)"
scenario "$(synced "$FULL")"
run sync >/dev/null
API=$OFFLINE
ST=$(run schedule i4 2026-12-22T08:00 90)
check "offline, a task the copy holds is read from it, and the block queued" "0|true|item_update|90" \
    "$ST|$(out .queued)|$(queue -r '.[-1].type')|$(queue -r '.[-1].args.duration.amount')"
ST=$(run review)
check "  and the views offline put it in the block" "2026-12-22|08:00|90" \
    "$(out '.tasks[] | select(.id == "i4") | .day')|$(out '.tasks[] | select(.id == "i4") | .time')|$(out '.tasks[] | select(.id == "i4") | .duration')"
ST=$(run schedule nowhere 2026-12-22T08:00 90)
check "  one it does not hold cannot be read, and nothing is queued" "1|could not read the task: unreachable|1" \
    "$ST|$(out .error)|$(queue length)"
ST=$(run schedule i2 2026-12-22T08:00 90)
check "  and a repeating one is refused offline too" "1|a repeating task's date is its rule, so it is scheduled in Todoist" \
    "$ST|$(out .error)"
API=$ONLINE
check "and the token nowhere, in all of it" " nowhere" "$(leaked)"

echo
SKIPPED=""
(( SKIP > 0 )) && SKIPPED=", $SKIP not exercised"
if (( FAIL > 0 )); then
    printf '  \033[31m%d passed, %d failed%s\033[0m\n' "$PASS" "$FAIL" "$SKIPPED"
    exit 1
fi
printf '  \033[32m%d passed%s\033[0m\n' "$PASS" "$SKIPPED"
exit 0
