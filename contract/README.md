# The contract with JayOS

JayOS's shell runs this package's command from `/usr/bin`: its top bar polls
`jayos-todoist status` for the count beside the icon, its Todoist popup lists
and closes tasks through it, its launcher searches and adds through it, and
its control room's Todoist page and doctor ask it whether the token works.
From 1.1.0 it also lists the tasks an Eisenhower matrix sorts and sets a
task's priority (`matrix`, `priority`), and the tasks a calendar marks on
its days (`calendar`); JayOS offers each only where `verbs.txt` of the
package installed names its verbs, so it can pin an earlier release. 1.1.0
also lists every open task for a review, adds a subtask and deletes a task
(`review`, `subtask`, `delete`), and takes a task's date away with
`postpone <id> none`. A `verbs.txt` that names `review` is of a release
whose `postpone` takes `none` and whose tasks carry `parent_id` and `added`.
It
builds this package with a recipe of its own, from another repository. These
files are what the two sides agree on, in a form each side can test against
without the other's code. JayOS vendors a copy of this directory, records the
release it came from and each file's sha256, and holds its side to the copy --
a release's copy, since JayOS builds the release its recipe pins and vendors
the same one (`docs/RELEASES.md`).

| File | What it is | Made by |
|---|---|---|
| `VERSION` | The schema of the files below: 1. A reader refuses a newer one. | hand |
| `verbs.txt` | The verbs of `jayos-todoist`, in its dispatch's order. JayOS may run these and no others. | generated |
| `status-keys.txt` | The keys of the object `status`, `upcoming`, `project`, `due-soon`, `matrix`, `calendar` and `review` print. JayOS may read these and no others. Its header names the first four: 1.1.0 keeps the file as 1.0.1 has it, byte for byte, so that JayOS's copy and its sum still hold. | generated |
| `task-keys.txt` | The keys of each task, in that object's `tasks` and in every list of tasks a verb prints. JayOS may read these and no others. | generated |
| `projects-keys.txt` | The keys of the object `projects` prints. JayOS may read these and no others. | generated |
| `project-keys.txt` | The keys of each project in its `projects`. JayOS may read these and no others. | generated |
| `reply-keys.txt` | The keys of the envelope `complete`, `add`, `reopen`, `postpone`, `priority`, `subtask` and `delete` print: `id` is given where the verb made a task, which only `subtask` does. JayOS may read these and no others. | generated |
| `runtime.txt` | What the command reads and writes: the token file, the settings key, the overrides of both, the stand-in Todoist's address the package's own tests set, and the cache directory it keeps its last good answers in. JayOS's Todoist page and setup write the two files, and its doctor reads them. | generated |
| `steps.txt` | The verbs of `packaging/steps.sh` and their arguments: everything JayOS's recipe calls. | generated |
| `files.txt` | Every path the package installs, relative to `/`. JayOS reads it for where the command is; `tests/shell/test-packaging.sh` holds `steps.sh package` to it exactly, both ways. | hand |

The generated files are made by `tools/contract.sh`, which reads the code
rather than describing it, and which fails when any of them differs from
what the code now says (`tools/check.sh` runs it). After an intended change:

    tools/contract.sh --write

then commit the result, make a release, and pin it in JayOS
(`tools/package-release.sh jayos-todoist <version>` there).

The `.txt` files carry a header of `#` lines; a reader skips them.
