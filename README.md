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
- editing a task whole: its words, description, date and repetition,
  deadline, labels, priority, project and section; its comments; the labels
  and sections an editor offers; and a saved or typed filter
- putting a task in a time block on a calendar, and taking it out
- a copy of the account kept on this machine, and the changes made while
  Todoist cannot be reached, queued and sent once it can

It answers in JSON on stdout, keeps the last good answer and a copy of the
account for when Todoist cannot be reached, and reads the API token from a
file of its own or the shell's settings, sending it in a header and never
printing it. A change is a Sync command with a UUID of its own, written to
a queue on this machine before it is sent, so one made offline is sent by
the next change or `sync`, and one sent twice is made once.

Three things need care. `delete` cannot be undone, and Todoist deletes
the task's subtasks with it. Nothing here asks first: the shell holds a
removal for a while before it runs the verb. `review` lists up to 1000 open
tasks, so a list of exactly 1000 may have been cut, and a task past it is not
in the list. And a change Todoist cannot be reached for answers `ok` with
`queued` true, and is made later: a caller that took it for a failure and
made it again would make it twice. `sync` says a queued change Todoist
refused, once.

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
