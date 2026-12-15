# jayos-todoist

Todoist for the JayOS shell. `jayos-todoist` is the command the shell runs for
everything it shows of a Todoist account:

- the count beside the top bar's icon
- the tasks in its popup, today's, the days ahead or one project's, and
  closing, reopening and moving them, or taking a date away
- the tasks an Eisenhower matrix sorts by priority, and setting a task's
  priority
- the days a calendar marks
- a review of every open task, splitting one into subtasks and deleting a
  duplicate
- the launcher's search and quick add, into a default project where one is
  chosen
- the reminders of tasks about to fall due
- the Todoist page's check of the token

It answers in JSON on stdout, keeps the last good answer for when Todoist
cannot be reached, and reads the API token from a file of its own or the
shell's settings, sending it in a header and never printing it.

Two of its verbs need care. `delete` cannot be undone, and Todoist deletes
the task's subtasks with it. Nothing here asks first: the shell holds a
removal for a while before it runs the verb. `review` lists up to 1000 open
tasks, so a list of exactly 1000 may have been cut, and a task past it is not
in the list.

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
