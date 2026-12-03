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
run() { # run <args...>: stdout to $WORK/out, stderr to $WORK/err, the status echoed
    : > "$WORK/requests.jsonl"
    env -i PATH="$PATH" HOME="$WORK/home" XDG_CONFIG_HOME="$WORK/config" \
        XDG_CACHE_HOME="$WORK/cache" XDG_RUNTIME_DIR="$WORK/runtime" QS_SETTINGS="$SETTINGS" \
        TZ=UTC JAYOS_TODOIST_API="$API" ${EXTRA[@]+"${EXTRA[@]}"} \
        "$BIN" "$@" >"$WORK/out" 2>"$WORK/err"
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
check "a task is the five keys, due its date" \
    "id,content,priority,due,url|$YESTERDAY|https://app.todoist.com/app/task/t3" \
    "$(out '.tasks[0] | keys_unsorted | join(",")')|$(out '.tasks[0].due')|$(out '.tasks[0].url')"
check "one request, to the filter" "1|GET|/api/v1/tasks/filter" "$(asked)|$(first .method)|$(first .path)"
check "asking today | overdue, in English" "today | overdue|en" "$(first '.query.query[0]')|$(first '.query.lang[0]')"
check "the token in the Authorization header as a bearer" "Bearer $TOKEN" "$(first '.headers.authorization')"
check "under the name Todoist has always seen" "quickshell-todoist/1.0" "$(first '.headers["user-agent"]')"
check "and the token nowhere else" " nowhere" "$(leaked)"

echo
echo "status: each way a request fails"
for c in "401|unauthorised" "403|unauthorised" "500|http 500" "404|http 404"; do
    code=${c%%|*}
    scenario "$(answer 'GET /api/v1/tasks/filter' "$code" '{"error": "no"}')"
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
check "a failure is an empty list, and success" "0|[]" "$ST|$(cat "$WORK/out")"

echo
echo "complete"
scenario '{"POST /api/v1/tasks/6X7rM8997g3RQmvh/close": [{"status": 204}]}'
ST=$(run complete 6X7rM8997g3RQmvh)
check "a close is one POST to the task's close, with no body" "0|true|1|POST|/api/v1/tasks/6X7rM8997g3RQmvh/close|null" \
    "$ST|$(out .ok)|$(asked)|$(first .method)|$(first .path)|$(first .body)"
check "  carrying the token as status does" "Bearer $TOKEN" "$(first '.headers.authorization')"
scenario '{"POST /api/v1/tasks/6X7rM8997g3RQmvh/close": [{"status": 404, "body": {"error": "Task not found"}}]}'
ST=$(run complete 6X7rM8997g3RQmvh)
check "a refused close exits 1 and says so, and no more" "1|false|could not close the task" \
    "$ST|$(out .ok)|$(out .error)"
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
scenario '{"POST /api/v1/tasks/t1/close": [{"status": 429, "headers": {"Retry-After": "0"}}, {"status": 204}]}'
ST=$(run complete t1)
check "a close refused with 429 is sent again, once" "0|true|2" "$ST|$(out .ok)|$(asked)"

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
