#!/usr/bin/env bash
#
# The command line, exercised through the real binary, with no token and no
# network.
#
#   tests/shell/test-cli.sh
#
# Runs the program in JAYOS_TODOIST_BIN_DIR, or target/release, or
# target/debug, the first that holds it. tools/check.sh points it at the
# debug build it has just made, and packaging/steps.sh's check at the release
# build it is about to package.
#
# WHY THIS EXISTS, NEXT TO THE RUST TESTS
#
# `cargo test` covers the functions: the token's redaction, the unwrapping of
# a response, the sort, the date hint. It cannot cover what JayOS actually
# sees, which is stdout and the exit status of a command it runs with no
# terminal -- the top bar polls `status`, the popup and the launcher run the
# rest, and every one of them parses stdout as JSON. A diagnostic on stdout,
# or a verb that answers nothing where it should answer an empty list, is a
# widget that draws nothing and says nothing, and only a run of the binary
# finds it.
#
# Every case runs with a home, a config root and a settings file of its own,
# so the machine's token is never read, and with no token there is nothing to
# send: no case here reaches the network. The one section that gives a token
# gives JAYOS_TODOIST_API a value the program refuses too, so that a request
# it did make would be sent nowhere.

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

if [[ ! -x "$BIN" ]]; then
    echo "  no jayos-todoist in $DIR: run cargo build, or set JAYOS_TODOIST_BIN_DIR" >&2
    exit 2
fi
if ! command -v jq >/dev/null 2>&1; then
    # jq, not python3: JayOS has no Python, and jq is in the recipes'
    # checkdepends. Every case below reads JSON, so with no jq none can run.
    echo "  test-cli not exercised: jq is not installed" >&2
    exit 2
fi

PASS=0
FAIL=0
SKIP=0
WORK="$(mktemp -d "${TMPDIR:-/tmp}/jayos-todoist-cli.XXXXXX")" || exit 2
trap 'rm -rf "${WORK:?}"' EXIT

pass() { PASS=$((PASS + 1)); printf '  \033[32mok\033[0m   %s\n' "$1"; }
bad()  { FAIL=$((FAIL + 1)); printf '  \033[31mfail\033[0m %s\n' "$1"; }
skip() { printf '  skip %s\n' "$1"; SKIP=$((SKIP + 1)); }
check() { # check <what> <expected> <actual>
    if [[ "$2" == "$3" ]]; then pass "$1"; else
        bad "$1"; printf '         expected: %s\n' "$2"; printf '         actual:   %s\n' "$3"; fi
}

# A home of its own: no token file, and a settings file the case writes. The
# shell's own variables are dropped too, so a desktop's QS_SHELL_DIR cannot
# point the settings read at the real ones.
mkdir -p "$WORK/home" "$WORK/config/quickshell" "$WORK/runtime"
SETTINGS="$WORK/config/quickshell/settings.json"
EXTRA=()
run() { # run <args...>: stdout to $WORK/out, stderr to $WORK/err, the status echoed
    env -i PATH="$PATH" HOME="$WORK/home" XDG_CONFIG_HOME="$WORK/config" \
        XDG_RUNTIME_DIR="$WORK/runtime" QS_SETTINGS="$SETTINGS" ${EXTRA[@]+"${EXTRA[@]}"} \
        "$BIN" "$@" <"${STDIN:-/dev/null}" >"$WORK/out" 2>"$WORK/err"
    echo $?
}

echo
echo "no token: the shapes the shell reads"
printf '{}\n' > "$SETTINGS"
ST=$(run status)
check "status answers that nothing is configured, and succeeds" \
    '0|{"configured":false,"count":0,"overdue":0,"tasks":[],"error":"","stale":false,"cached_at":"","offline":false,"synced_at":"","queued":0}' "$ST|$(cat "$WORK/out")"
ST=$(run)
check "and no verb at all is status" \
    '0|{"configured":false,"count":0,"overdue":0,"tasks":[],"error":"","stale":false,"cached_at":"","offline":false,"synced_at":"","queued":0}' "$ST|$(cat "$WORK/out")"
ST=$(run search milk)
check "search answers an empty list, and succeeds" "0|[]" "$ST|$(cat "$WORK/out")"
ST=$(run upcoming)
check "upcoming answers as status does" \
    '0|{"configured":false,"count":0,"overdue":0,"tasks":[],"error":"","stale":false,"cached_at":"","offline":false,"synced_at":"","queued":0}' "$ST|$(cat "$WORK/out")"
ST=$(run project 6Jf8VQXxpwv56VQ7)
check "and so does project" \
    '0|{"configured":false,"count":0,"overdue":0,"tasks":[],"error":"","stale":false,"cached_at":"","offline":false,"synced_at":"","queued":0}' "$ST|$(cat "$WORK/out")"
ST=$(run projects)
check "projects answers that nothing is configured, with no projects" \
    '0|{"configured":false,"projects":[],"error":"","stale":false,"cached_at":"","offline":false,"synced_at":""}' "$ST|$(cat "$WORK/out")"
ST=$(run due-soon 10)
check "due-soon answers as status does" \
    '0|{"configured":false,"count":0,"overdue":0,"tasks":[],"error":"","stale":false,"cached_at":"","offline":false,"synced_at":"","queued":0}' "$ST|$(cat "$WORK/out")"
ST=$(run matrix)
check "and so does matrix" \
    '0|{"configured":false,"count":0,"overdue":0,"tasks":[],"error":"","stale":false,"cached_at":"","offline":false,"synced_at":"","queued":0}' "$ST|$(cat "$WORK/out")"
ST=$(run calendar 42)
check "and calendar" \
    '0|{"configured":false,"count":0,"overdue":0,"tasks":[],"error":"","stale":false,"cached_at":"","offline":false,"synced_at":"","queued":0}' "$ST|$(cat "$WORK/out")"
ST=$(run review)
check "and review" \
    '0|{"configured":false,"count":0,"overdue":0,"tasks":[],"error":"","stale":false,"cached_at":"","offline":false,"synced_at":"","queued":0}' "$ST|$(cat "$WORK/out")"
check "and with no token, nothing is kept: no cache is made" "none" \
    "$(if [[ -e "$WORK/home/.cache" ]]; then echo made; else echo none; fi)"
ST=$(run complete 6X7rM8997g3RQmvh)
check "complete fails with the reason in the envelope" '1|false|no token configured' \
    "$ST|$(jq -r '.ok' "$WORK/out")|$(jq -r '.error' "$WORK/out")"
ST=$(run add buy milk)
check "and so does add" '1|false|no token configured' \
    "$ST|$(jq -r '.ok' "$WORK/out")|$(jq -r '.error' "$WORK/out")"
ST=$(run reopen 6X7rM8997g3RQmvh)
check "and reopen" '1|false|no token configured' \
    "$ST|$(jq -r '.ok' "$WORK/out")|$(jq -r '.error' "$WORK/out")"
ST=$(run postpone 6X7rM8997g3RQmvh tomorrow)
check "and postpone" '1|false|no token configured' \
    "$ST|$(jq -r '.ok' "$WORK/out")|$(jq -r '.error' "$WORK/out")"
# No token is said before the id and the level are read, as postpone's is,
# so a caller with neither set up is told the one thing that is wrong first.
for args in "priority 6X7rM8997g3RQmvh p1" "priority 6X7rM8997g3RQmvh" "priority ../x p9"; do
    # Split on purpose: each is a verb and its words, as a caller sends them.
    # shellcheck disable=SC2086
    ST=$(run $args)
    check "and $args" '1|false|no token configured' \
        "$ST|$(jq -r '.ok' "$WORK/out")|$(jq -r '.error' "$WORK/out")"
done
# And for subtask and delete, before the id, the text and the day.
for args in "subtask t1 --due tomorrow Write it" "subtask" "subtask ../x" "subtask t1" \
    "subtask t1 --due someday Write it" "delete t1" "delete" "delete ../x" "postpone t1 none"; do
    # shellcheck disable=SC2086
    ST=$(run $args)
    check "and $args" '1|false|no token configured' \
        "$ST|$(jq -r '.ok' "$WORK/out")|$(jq -r '.error' "$WORK/out")"
done
# And for every change 1.2.0 adds, and sync, before the id, the fields and
# what stdin holds; the lists answer as a view does, not configured.
for args in "edit t1 --content x" "edit" "edit ../x --priority p9" "edit t1 --bogus x" "comment t1" \
    "comment" "comment t1 words" "schedule t1 2026-12-20T09:00 30" "schedule" "schedule t1 x y" \
    "unschedule t1" "unschedule" "sync"; do
    # shellcheck disable=SC2086
    ST=$(run $args)
    check "and $args" '1|false|no token configured' \
        "$ST|$(jq -r '.ok' "$WORK/out")|$(jq -r '.error' "$WORK/out")"
done
ST=$(run labels)
check "labels answers that nothing is configured" \
    '0|{"configured":false,"labels":[],"error":"","stale":false,"cached_at":"","offline":false,"synced_at":""}' \
    "$ST|$(cat "$WORK/out")"
ST=$(run sections)
check "and so does sections" \
    '0|{"configured":false,"sections":[],"error":"","stale":false,"cached_at":"","offline":false,"synced_at":""}' \
    "$ST|$(cat "$WORK/out")"
ST=$(run comments t1)
check "and comments" \
    '0|{"configured":false,"comments":[],"error":"","stale":false,"cached_at":"","offline":false,"synced_at":""}' \
    "$ST|$(cat "$WORK/out")"
ST=$(run filter today)
check "and filter, as status does" \
    '0|{"configured":false,"count":0,"overdue":0,"tasks":[],"error":"","stale":false,"cached_at":"","offline":false,"synced_at":"","queued":0}' \
    "$ST|$(cat "$WORK/out")"
ST=$(run sync)
check "sync's answer with no token is its own shape, ok false" \
    'ok,error,full,synced_at,tasks,sent,queued,dropped|no token configured' \
    "$(jq -r 'keys_unsorted | join(",")' "$WORK/out")|$(jq -r .error "$WORK/out")"
check "  and nothing is kept, a queue no more than a view" "none" \
    "$(if [[ -e "$WORK/home/.cache" ]]; then echo made; else echo none; fi)"

# The settings key, in each shape that means "not configured": a null, a
# false, an empty string, spaces, and a zero, which the Python read as falsy.
for value in null false '""' '"   "' 0; do
    printf '{"todoistToken": %s}\n' "$value" > "$SETTINGS"
    ST=$(run status)
    check "todoistToken $value is no token" "0|false" "$ST|$(jq -r '.configured' "$WORK/out")"
done
# An empty token file is no token: the settings are read in its place, and
# here they hold none.
printf '' > "$WORK/config/quickshell/todoist-token"
printf '{}\n' > "$SETTINGS"
ST=$(run status)
check "an empty token file is no token" "0|false" "$ST|$(jq -r '.configured' "$WORK/out")"
rm -f "$WORK/config/quickshell/todoist-token"

echo
echo "check, which a person reads"
ST=$(run check)
check "check with no token exits 1" 1 "$ST"
check "and says so on its first line" "no token configured" "$(head -n 1 "$WORK/out")"
check "naming the token file under the config root it reads" "1" \
    "$(grep -cF "install -m600 /dev/null $WORK/config/quickshell/todoist-token" "$WORK/out")"

echo
echo "what is not a verb"
ST=$(run frobnicate)
check "an unknown verb exits 2, the status for a command that ran nothing" 2 "$ST"
check "with an envelope on stdout that says which" "false|unknown command: frobnicate" \
    "$(jq -r '.ok' "$WORK/out")|$(jq -r '.error' "$WORK/out")"
check "and the verbs it has on stderr" "1" \
    "$(grep -c 'expected one of: status, complete, check, add, search, upcoming, project, projects, reopen, postpone, due-soon, matrix, calendar, priority, review, subtask, delete, edit, comments, comment, labels, sections, filter, schedule, unschedule, sync$' "$WORK/err")"

echo
echo "with a token: each refusal before any request"
# A token, and JAYOS_TODOIST_API set to a value the program refuses: the
# program says so on stderr as it makes its client, which it does only once
# the words are read, so a refusal with that line absent is one made before
# any request, and a request it did make would be sent nowhere. The two last
# cases are the control: words that pass reach the client, and say so.
install -m600 /dev/null "$WORK/config/quickshell/todoist-token"
printf 'cli-token-5e2d\n' > "$WORK/config/quickshell/todoist-token"
EXTRA=(JAYOS_TODOIST_API=https://refused.invalid/api/v1 TZ=UTC)
refused() { # refused <message> <args...>
    local want=$1 st
    shift
    st=$(run "$@")
    check "$*: refused, saying so, before any request" "1|false|$want|0" \
        "$st|$(jq -r '.ok' "$WORK/out")|$(jq -r '.error' "$WORK/out")|$(grep -c 'nothing is sent' "$WORK/err")"
}
SUB_ID="subtask needs a task id"
SUB_TEXT="subtask needs some text"
SUB_DUE="subtask's --due takes today, tomorrow, next week, or a date from today on, YYYY-MM-DD"
refused "$SUB_ID" subtask
refused "$SUB_ID" subtask ../x Write it
refused "$SUB_ID" subtask "6X7?x=1" Write it
refused "$SUB_ID" subtask --due tomorrow
refused "$SUB_TEXT" subtask t1
refused "$SUB_TEXT" subtask t1 "  "
refused "$SUB_TEXT" subtask t1 --due tomorrow
# No text and a day no date reads: the text is said first, the order the
# refusals are listed in.
refused "$SUB_TEXT" subtask t1 --due someday
refused "$SUB_DUE" subtask t1 --due someday Write it
refused "$SUB_DUE" subtask t1 --due none Write it
refused "$SUB_DUE" subtask t1 --due 2000-01-01 Write it
refused "$SUB_DUE" subtask t1 --due next month Write it
refused "$SUB_DUE" subtask t1 Write it --due
refused "$SUB_DUE" subtask t1 --due today --due tomorrow Write it
refused "delete needs a task id" delete
refused "delete needs a task id" delete ../projects
refused "delete needs a task id" delete "6X7/close"
POSTPONE="postpone takes tomorrow, next week, none, or a date from today on, YYYY-MM-DD"
refused "$POSTPONE" postpone t1 "no date"
refused "$POSTPONE" postpone t1 clear
refused "$POSTPONE" postpone t1 someday
EDIT_ID="edit needs a task id"
refused "$EDIT_ID" edit
refused "$EDIT_ID" edit --content x
refused "$EDIT_ID" edit ../x --content x
refused "$EDIT_ID" edit "6X7?x=1" --priority p1
refused "edit takes one task id; its words go in --content, or on stdin" edit t1 call the bank
refused "edit needs something to change" edit t1
refused "edit does not take --title" edit t1 --title x
refused "edit does not take --" edit t1 -- x
refused "edit was given --content twice" edit t1 --content a --content=b
refused "edit's --due needs a value" edit t1 --due
refused "edit's content cannot be empty" edit t1 --content "  "
refused "edit's content cannot be empty" edit t1 --content=
refused "edit's priority takes 1, 2, 3 or 4, or p1 to p4, p1 the highest" edit t1 --priority p5
refused "edit's deadline takes YYYY-MM-DD, or none" edit t1 --deadline tomorrow
refused "edit's deadline takes YYYY-MM-DD, or none" edit t1 --deadline 2026-02-30
refused "edit's labels are names split by commas, or none" edit t1 --labels "a,,b"
refused "edit's labels are names split by commas, or none" edit t1 --labels ""
refused "edit's project takes an id" edit t1 --project ../x
refused "edit's section takes an id" edit t1 --section "a b"
refused "edit moves a task to a project or to a section, not both" edit t1 --project p1 --section s1
refused "edit's due takes words Todoist reads as a date, or none" edit t1 --due " "
printf 'not json' > "$WORK/stdin"
STDIN="$WORK/stdin" refused "edit's stdin is a JSON object of the fields to change" edit t1 --stdin
printf '["content"]' > "$WORK/stdin"
STDIN="$WORK/stdin" refused "edit's stdin is a JSON object of the fields to change" edit t1 --stdin
printf '{"title": "x"}' > "$WORK/stdin"
STDIN="$WORK/stdin" refused "edit's stdin does not take title" edit t1 --stdin
printf '{"content": "x"}' > "$WORK/stdin"
STDIN="$WORK/stdin" refused "edit was given content twice" edit t1 --content y --stdin
printf '{"content": 7}' > "$WORK/stdin"
STDIN="$WORK/stdin" refused "edit's content is text" edit t1 --stdin
head -c 70000 /dev/zero | tr '\0' a > "$WORK/stdin"
STDIN="$WORK/stdin" refused "edit takes 65536 bytes on stdin at most" edit t1 --stdin
printf '\xff\xfe' > "$WORK/stdin"
STDIN="$WORK/stdin" refused "edit's stdin is not UTF-8 text" edit t1 --stdin
refused "comment needs a task id" comment
refused "comment needs a task id" comment ../x
refused "comment reads its text from stdin, and takes only a task id" comment t1 call the bank
refused "comment needs some text on stdin" comment t1
printf '  \n \n' > "$WORK/stdin"
STDIN="$WORK/stdin" refused "comment needs some text on stdin" comment t1
head -c 15001 /dev/zero | tr '\0' a > "$WORK/stdin"
STDIN="$WORK/stdin" refused "a comment is 15000 characters at most" comment t1
SCHEDULE="schedule takes a start, YYYY-MM-DDTHH:MM, and minutes from 1 to 1440"
refused "schedule needs a task id" schedule
refused "schedule needs a task id" schedule ../x 2026-12-20T09:00 30
refused "$SCHEDULE" schedule t1
refused "$SCHEDULE" schedule t1 30
refused "$SCHEDULE" schedule t1 2026-12-20T09:00
refused "$SCHEDULE" schedule t1 2026-12-20T09:00 0
refused "$SCHEDULE" schedule t1 2026-12-20T09:00 1441
refused "$SCHEDULE" schedule t1 2026-12-20T09:00 half
refused "$SCHEDULE" schedule t1 2026-12-20T25:00 30
refused "$SCHEDULE" schedule t1 2026-12-20 30
refused "$SCHEDULE" schedule t1 2026-12-20T09:00:00 30
refused "$SCHEDULE" schedule t1 tomorrow 9am 30
refused "unschedule needs a task id" unschedule
refused "unschedule needs a task id" unschedule "a/b"
ST=$(run delete t1)
check "delete t1 passes the refusals, reaches the client, sends nothing, and is queued" \
    "0|true|true|1" \
    "$ST|$(jq -r '.ok' "$WORK/out")|$(jq -r '.queued' "$WORK/out")|$(grep -c 'nothing is sent' "$WORK/err")"
ST=$(run subtask t1 --due today Write it)
check "and so does subtask t1 --due today Write it" "1|could not add the subtask: unreachable|1" \
    "$ST|$(jq -r '.error' "$WORK/out")|$(grep -c 'nothing is sent' "$WORK/err")"
EXTRA=()
rm -f "$WORK/config/quickshell/todoist-token"

echo
echo "stdout is only ever the answer"
# Every verb whose stdout the shell parses, each answering one JSON document
# and nothing else, with no token: a diagnostic on stdout is a widget that
# draws nothing.
printf '{}\n' > "$SETTINGS"
for args in "status" "search milk" "complete 1" "add milk" "upcoming" "upcoming 3" "project 1" "project" "projects" \
    "reopen 1" "postpone 1 tomorrow" "postpone 1" "postpone 1 none" "due-soon" "due-soon 15" "matrix" "matrix 3" \
    "calendar" "calendar 10" "priority 1 p1" "priority 1" "priority" "review" "subtask 1 x" "subtask" \
    "delete 1" "delete" "edit 1 --content x" "edit" "comments 1" "comments" "comment 1" "labels" "sections" \
    "sections 1" "filter today" "filter" "schedule 1 2026-12-20T09:00 30" "unschedule 1" "sync"; do
    # shellcheck disable=SC2086
    run $args >/dev/null
    check "$args prints exactly one JSON document" "1" "$(jq -s 'length' "$WORK/out" 2>/dev/null || echo none)"
done

echo
SKIPPED=""
(( SKIP > 0 )) && SKIPPED=", $SKIP not exercised"
if (( FAIL > 0 )); then
    printf '  \033[31m%d passed, %d failed%s\033[0m\n' "$PASS" "$FAIL" "$SKIPPED"
    exit 1
fi
printf '  \033[32m%d passed%s\033[0m\n' "$PASS" "$SKIPPED"
exit 0
