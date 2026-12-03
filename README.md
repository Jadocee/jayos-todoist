# jayos-todoist

Todoist for the JayOS shell. `jayos-todoist` is the command the shell runs
for everything it shows of a Todoist account: the count beside the top bar's
icon, the tasks in its popup, the launcher's search and quick add, and the
Todoist page's check of the token. It answers in JSON on stdout, and reads
the API token from a file of its own or the shell's settings, sending it in a
header and never printing it.

`docs/TODOIST.md` is the account: each verb, what it asks Todoist, what it
prints, and which of those claims stand on a test and which only on reading
Todoist's API reference. `docs/RELEASES.md` is how a release is made, and
`contract/README.md` what JayOS may rely on.

## Building

    cd packaging/arch && makepkg -si     # the package, from this checkout
    tools/check.sh                       # everything this repository checks

JayOS builds a release instead, from its own recipe, which pins one by tag
and commit.

## What it needs

- A Todoist API token, from Todoist's Settings, Integrations, Developer. Put
  it in `~/.config/quickshell/todoist-token`, made with
  `install -m600 /dev/null ~/.config/quickshell/todoist-token`, or in the
  shell's Todoist page. `jayos-todoist check` says whether it works.

## Licence

MIT, as `LICENSE` says.
