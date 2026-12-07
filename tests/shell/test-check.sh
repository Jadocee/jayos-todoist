#!/usr/bin/env bash
#
# tools/check.sh's own gates: which files it reads as shell scripts, what its
# ShellCheck step answers, and what its crate step answers of Clippy.
#
#   tests/shell/test-check.sh
#
# WHY THIS EXISTS. A check that reads fewer files than it should, or takes a
# ShellCheck or a Clippy that checked nothing for one that found nothing,
# still ends on "ok, nothing to fix", and is then evidence for a tree it never
# examined. The functions are lifted out of tools/check.sh by name and run,
# rather than tools/check.sh whole, which builds the crate and runs every
# suite, this one among them. jayos-bitwarden's tests/shell/test-check.sh is
# the model, case for case where the two checks agree. (A comment line whose
# first word is ShellCheck's name is read as a directive, so prose here wraps
# before it.)
#
# RUN: the list in a scratch git repository holding a file of each kind the
# check reads and of each kind it passes by, and in a copy of it outside git;
# the ShellCheck step against stand-in ShellChecks that answer each way
# ShellCheck can and write down what they were asked; the crate step against
# a stand-in cargo that answers each subcommand as a file says, with Clippy
# and without it, and with mold and without it; and, where a ShellCheck that
# takes --extended-analysis is installed, the real one over a warning and an
# info seeded into a script. Exit 0 when every case passes, 1 when any fails,
# 2 when it could not run (no git, or no tools/check.sh to read).

set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
CHECK="$ROOT/tools/check.sh"
[[ -r "$CHECK" ]] || { echo "  test-check not exercised: cannot read tools/check.sh" >&2; exit 2; }
command -v git >/dev/null 2>&1 || { echo "  test-check not exercised: git is not installed" >&2; exit 2; }

WORK="$(mktemp -d "${TMPDIR:-/tmp}/jayos-todoist-check-test.XXXXXX")" || exit 2
trap 'rm -rf "${WORK:?}"' EXIT

PASS=0
FAIL=0
SKIP=0
pass() { PASS=$((PASS + 1)); printf '  \033[32mok\033[0m   %s\n' "$1"; }
bad()  { FAIL=$((FAIL + 1)); printf '  \033[31mfail\033[0m %s\n' "$1"; }
skip() { printf '  skip %s\n' "$1"; SKIP=$((SKIP + 1)); }
check() { # check <what> <expected> <actual>
    if [[ "$2" == "$3" ]]; then pass "$1"; else
        bad "$1"; printf '         expected: %s\n' "$2"; printf '         actual:   %s\n' "$3"; fi
}

extract() { # extract <name>: the function, from its opening line to the } that closes it
    awk -v fn="$1" '
        $0 ~ "^" fn "\\(\\) \\{" { on = 1 }
        on { print }
        on && /^\}$/ { exit }
    ' "$CHECK"
}
for fn in run known_files shell_scripts syntax rust_checks shellcheck_all; do
    [[ -n "$(extract "$fn")" ]] || { echo "  test-check: $fn() not found in tools/check.sh" >&2; exit 1; }
    eval "$(extract "$fn")"
done

# A PATH of links to every command this machine's PATH holds but those named,
# so that a machine that has them runs a case as one that does not.
path_without() { # path_without <dir> <name>...
    local dir=$1 d f n not
    local -a dirs=()
    shift
    mkdir -p "$dir"
    IFS=: read -ra dirs <<<"$PATH"
    for d in "${dirs[@]}"; do
        [[ "$d" == /* && -d "$d" ]] || continue
        for f in "$d"/*; do
            n=${f##*/}
            [[ -e "$dir/$n" || ! -x "$f" || -d "$f" ]] && continue
            for not in "$@"; do
                [[ "$n" == "$not" ]] && continue 2
            done
            ln -s "$f" "$dir/$n"
        done
    done
}

# Git with nothing of this machine's.
export HOME="$WORK/home" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL="$WORK/home/.gitconfig"
mkdir -p "$HOME"
git config --global user.name scratch
git config --global user.email scratch@example.invalid
git config --global init.defaultBranch main

# What tools/check.sh's run() files a step under, as its summary reads them.
FAILED=()
SKIPPED=()
PARTIAL=()
# Read by run(), which the cases take out of tools/check.sh and eval, out of
# ShellCheck's sight.
# shellcheck disable=SC2034
LOG="$WORK/step.log"

# ── what the check reads as a shell script ───────────────────────────────────
echo
echo "the shell scripts tools/check.sh reads"
REPO="$WORK/repo"
mkdir -p "$REPO/packaging/arch" "$REPO/src"
cd "$REPO" || exit 2
git init -q .
printf 'echo a\n' > a.sh
printf '#!/bin/bash\necho b\n' > src/b
printf '#!/usr/bin/env bash\necho c\n' > src/c
printf '#!/bin/sh\necho d\n' > src/d
printf '#!/usr/bin/env -S bash -eu\necho e\n' > src/e
printf '#!/usr/bin/bash\necho i\n' > src/i
printf '#!/usr/bin/env python3\nprint("f")\n' > src/f
printf '#!/bin/zsh\necho h\n' > src/h
printf 'no #! here\n' > notes.txt
printf 'pkgname=x\n' > packaging/arch/PKGBUILD
printf 'echo gone\n' > deleted.sh
ln -s a.sh link.sh
printf 'ignored.sh\n' > .gitignore
printf 'echo ignored\n' > ignored.sh
git add -A && git commit -qm scratch
rm deleted.sh
printf 'echo new\n' > untracked.sh
SCRIPTS="a.sh src/b src/c src/d src/e src/i untracked.sh"
check "in a checkout: every .sh and every sh or bash #!, tracked or not yet added" "$SCRIPTS" \
    "$(shell_scripts | LC_ALL=C sort | paste -sd' ' -)"
check "  and not the recipe, python's #!, zsh's, a text file, a link, an ignored file or one deleted from the tree" "" \
    "$(shell_scripts | grep -xE 'packaging/arch/PKGBUILD|src/f|src/h|notes\.txt|link\.sh|ignored\.sh|deleted\.sh' | paste -sd' ' -)"
OUTSIDE="$WORK/outside"
cp -R "$REPO" "$OUTSIDE"
rm -rf "${OUTSIDE:?}/.git"
check "outside a checkout, every such file under the tree, ignored or not" \
    "a.sh ignored.sh src/b src/c src/d src/e src/i untracked.sh" \
    "$(cd "$OUTSIDE" && shell_scripts | LC_ALL=C sort | paste -sd' ' -)"
OUT=$(syntax 2>&1); ST=$?
check "the syntax step parses those scripts and the recipe, and nothing else" "0|  8 files parse" "$ST|$OUT"
printf 'if then\n' > src/broken.sh
OUT=$(syntax 2>&1); ST=$?
check "  and fails over one that does not parse, naming it" "1|1" "$ST|$(grep -c 'syntax error in src/broken.sh' <<<"$OUT")"
rm -f src/broken.sh

# ── what the ShellCheck step answers ─────────────────────────────────────────
echo
echo "the ShellCheck step"
# A ShellCheck that writes down each call's arguments and answers as two
# files say: its output, then its status.
SC="$WORK/sc"
mkdir -p "$SC/with"
cat > "$SC/with/shellcheck" <<EOF
#!/usr/bin/env bash
if [[ "\$1" == --version ]]; then
    printf 'ShellCheck - shell script analysis tool\nversion: 0.12.0\n'
    exit 0
fi
printf '%s\n' "\$*" >> "$SC/calls"
cat "$SC/says" 2>/dev/null
exit "\$(cat "$SC/status" 2>/dev/null || echo 0)"
EOF
chmod +x "$SC/with/shellcheck"
NO_SC="$WORK/path-without-shellcheck"
path_without "$NO_SC" shellcheck
step_says() { # step_says <PATH>: the step's status, then its output
    local out st
    out=$(cd "$REPO" && PATH="$1" shellcheck_all 2>&1); st=$?
    printf '%s|%s' "$st" "$out"
}

said=$(step_says "$NO_SC")
check "with no ShellCheck: could not run, which is not a pass, and says so" \
    "2|  no shellcheck, so no script was checked against it (pacman -S shellcheck)" "$said"
PATH="$NO_SC" run "ShellCheck" shellcheck_all >/dev/null
check "  which run() files as not exercised, and neither as passed nor as failed" "|ShellCheck|" \
    "${FAILED[*]-}|${SKIPPED[*]-}|${PARTIAL[*]-}"
SKIPPED=()

: > "$SC/calls"; : > "$SC/says"; echo 0 > "$SC/status"
said=$(step_says "$SC/with:$NO_SC")
check "a ShellCheck that finds nothing: the step passes, naming the version and counting the scripts" \
    "0|  ShellCheck 0.12.0 finds nothing at warning or above in 7 scripts" "$said"
ARGV=$(head -n 1 "$SC/calls")
check "  having asked for warning and above, sources followed from each script's directory, no dataflow analysis" \
    "-x -P SCRIPTDIR -S warning --extended-analysis=false -- $SCRIPTS" \
    "${ARGV%% -- *} -- $(tr ' ' '\n' <<<"${ARGV#* -- }" | LC_ALL=C sort | paste -sd' ' -)"
check "  once, over every script" "1" "$(wc -l < "$SC/calls")"

printf 'a.sh:1:1: warning: x is referenced but not assigned. [SC2154]\n' > "$SC/says"
echo 1 > "$SC/status"
said=$(step_says "$SC/with:$NO_SC")
check "findings at warning and above: the step fails, and ShellCheck's own lines name them" "1|1" \
    "${said%%|*}|$(grep -c '^a.sh:1:1: warning' <<<"${said#*|}")"
printf "shellcheck: unrecognized option '--extended-analysis=false'\n" > "$SC/says"
for st in 3 4 2; do
    echo "$st" > "$SC/status"
    said=$(step_says "$SC/with:$NO_SC")
    check "a ShellCheck that exits $st, refusing an option or a file: could not run, which is not a pass" "2|1" \
        "${said%%|*}|$(grep -c "could not check (exit $st)" <<<"$said")"
done
EMPTY="$WORK/empty"
mkdir -p "$EMPTY"
git -C "$EMPTY" init -q .
said=$(cd "$EMPTY" && PATH="$SC/with:$NO_SC" shellcheck_all 2>&1); st=$?
check "a tree with no shell scripts: could not run, having examined nothing" \
    "2|  no shell scripts found; this step examined nothing" "$st|$said"

# The real one, over a warning seeded into a script and over an info.
REAL=$(command -v shellcheck 2>/dev/null || true)
if [[ -z "$REAL" ]]; then
    skip "the real ShellCheck over seeded findings not exercised: shellcheck is not installed"
elif ! printf '#!/bin/sh\ntrue\n' | "$REAL" --extended-analysis=false -S warning - >/dev/null 2>&1; then
    skip "the real ShellCheck over seeded findings not exercised: $("$REAL" --version 2>/dev/null | sed -n 's/^version: //p') refuses --extended-analysis"
else
    SEEDED="$WORK/seeded"
    mkdir -p "$SEEDED"
    git -C "$SEEDED" init -q .
    printf '#!/usr/bin/env bash\nf() {\n    local d=$(date)\n    printf "%%s\\n" "$d"\n}\nf\n' > "$SEEDED/warning.sh"
    git -C "$SEEDED" add -A && git -C "$SEEDED" commit -qm seeded
    out=$(cd "$SEEDED" && PATH="$(dirname "$REAL"):$NO_SC" shellcheck_all 2>&1); st=$?
    # The finding's own line, not the "For more information" footer, which
    # names the code a second time.
    check "a declaration that masks a status (SC2155, a warning): the step fails, naming it" "1|1" \
        "$st|$(grep -c 'SC2155 (warning)' <<<"$out")"
    rm -f "${SEEDED:?}/warning.sh"
    printf '#!/usr/bin/env bash\nx=$1\necho $x\n' > "$SEEDED/info.sh"
    git -C "$SEEDED" add -A && git -C "$SEEDED" commit -qm info
    out=$(cd "$SEEDED" && PATH="$(dirname "$REAL"):$NO_SC" shellcheck_all 2>&1); st=$?
    check "an unquoted expansion (SC2086, an info): the step passes, since info is taste" "0" "$st"
fi

# ── what the crate step answers of Clippy ────────────────────────────────────
echo
echo "the crate step's Clippy"
# A cargo that writes down each call -- the RUSTFLAGS it was given, in
# brackets, then its arguments -- and answers each subcommand as a file
# says, Clippy's presence among them; and an ld.mold for the step to find.
CB="$WORK/cargo"
mkdir -p "$CB/bin" "$CB/no-mold"
cat > "$CB/bin/cargo" <<EOF
#!/usr/bin/env bash
printf '[%s]|%s\n' "\${RUSTFLAGS-<unset>}" "\$*" >> "$CB/calls"
if [[ "\$1" == clippy && "\${2-}" == --version ]]; then
    [[ -e "$CB/no-clippy" ]] && { echo "error: no such command: clippy" >&2; exit 101; }
    echo "clippy 0.1.100"
    exit 0
fi
if [[ "\$1" == fmt && "\${2-}" == --version ]]; then
    echo "rustfmt 1.11.0"
    exit 0
fi
exit "\$(cat "$CB/\$1.status" 2>/dev/null || echo 0)"
EOF
printf '#!/bin/sh\nexit 0\n' > "$CB/bin/ld.mold"
chmod +x "$CB/bin/cargo" "$CB/bin/ld.mold"
ln -s "$CB/bin/cargo" "$CB/no-mold/cargo"
# The cases read the RUSTFLAGS cargo is handed, so the caller's go first.
unset RUSTFLAGS
NO_TOOLS="$WORK/path-without-cargo"
path_without "$NO_TOOLS" cargo ld.mold shellcheck
# Read by rust_checks, taken out of tools/check.sh and eval'd as run() is.
# shellcheck disable=SC2034
TARGET="$WORK/target"
crate() { # crate <PATH>: rust_checks' status, then its output
    local out st
    : > "$CB/calls"
    out=$(PATH="$1" rust_checks 2>&1); st=$?
    printf '%s|%s' "$st" "$out"
}
clippy_calls() { grep -F '|clippy' "$CB/calls" | paste -sd'|' -; }

said=$(crate "$CB/bin:$NO_TOOLS")
check "with Clippy: the step passes, saying Clippy found nothing" "0|1" \
    "${said%%|*}|$(grep -cxF '  Clippy finds nothing, every warning counted as an error' <<<"${said#*|}")"
check "  over every target, locked, every warning an error, after the build, the tests and the format" \
    "build --locked|test --locked|fmt --check|clippy --all-targets --locked -- -D warnings" \
    "$(cut -d'|' -f2- "$CB/calls" | grep -vE -- '--version$' | paste -sd'|' -)"
check "  through the RUSTFLAGS the build took, which with mold installed is none set" \
    "[<unset>]|clippy --version|[<unset>]|clippy --all-targets --locked -- -D warnings" "$(clippy_calls)"
said=$(crate "$CB/no-mold:$NO_TOOLS")
check "with no mold: Clippy takes the build's empty RUSTFLAGS too, so nothing is built twice" "0|[]|[]|[]" \
    "${said%%|*}|$(grep -E '\|(build|test|clippy --all-targets)' "$CB/calls" | cut -d'|' -f1 | paste -sd'|' -)"

echo 101 > "$CB/clippy.status"
said=$(crate "$CB/bin:$NO_TOOLS")
check "Clippy finding anything: the step fails, and does not say Clippy found nothing" "1|0" \
    "${said%%|*}|$(grep -c 'Clippy finds nothing' <<<"$said")"
rm -f "${CB:?}/clippy.status"

touch "$CB/no-clippy"
said=$(crate "$CB/bin:$NO_TOOLS")
check "with no Clippy: a counted skip, and the step passes over the rest" \
    "0|  skip Clippy not exercised: cargo clippy is not installed" \
    "${said%%|*}|$(grep -F 'Clippy' <<<"${said#*|}")"
check "  having asked cargo whether it has Clippy, and run nothing of it" "[<unset>]|clippy --version" \
    "$(clippy_calls)"
PATH="$CB/bin:$NO_TOOLS" run "the crate" rust_checks >/dev/null
check "  which run() files among the cases not exercised, and the step as passed" \
    "||the crate: Clippy not exercised: cargo clippy is not installed" \
    "${FAILED[*]-}|${SKIPPED[*]-}|${PARTIAL[*]-}"
PARTIAL=()
rm -f "${CB:?}/no-clippy"

# And both steps are run, the call that makes each part of the check.
CODE=$(grep -vE '^[[:space:]]*#' "$CHECK")
check "tools/check.sh runs the crate step and the ShellCheck step, each through run()" "1|1" \
    "$(grep -cxF 'run "the crate" rust_checks' <<<"$CODE")|$(grep -cxF 'run "ShellCheck" shellcheck_all' <<<"$CODE")"

echo
# Not SKIPPED: that is run()'s array, which the cases above read.
SKIP_NOTE=""
(( SKIP > 0 )) && SKIP_NOTE=", $SKIP not exercised"
if (( FAIL )); then
    printf '  \033[31m%d passed, %d failed%s\033[0m\n' "$PASS" "$FAIL" "$SKIP_NOTE"
    exit 1
fi
printf '  \033[32m%d passed%s\033[0m\n' "$PASS" "$SKIP_NOTE"
exit 0
