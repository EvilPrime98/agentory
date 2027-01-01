# Project settings live in the project

A project's custom name, commands, hidden detected commands, default shell, worktree choice, docs
and issues folders, and the arguments, models and efforts of its skills and docs are saved in
`<project>/.agentory/project.json`. Copying or cloning the folder brings them along.

The rest stays in `projects.json`:

- The id, folder name, path and list order describe this machine.
- The GitHub account and commit author are personal identity. A committed file would publish an email
  address, and a cloned repository could choose who commits.
- Whether the extras are folded is view state, and would dirty git on each fold.
- Everything of the Global project, whose folder is the home folder.

The project file wins over `projects.json`, which fills the keys the file lacks. That covers
settings not moved yet, and folders that are missing or read-only. A save writes only the keys that
changed, and `projects.json.bak` holds the list from before the first move.

The limits that follow:

- A cloned repository can bring custom commands, skill arguments and models. They run only when
  asked for, but the sidebar shows a command's name, not its line.
- `workflow`, `graphify` and `tasks` take the nearest folder with `.agentory` as the project, so a
  registered subfolder of a monorepo that gains one stops resolving to its parent.
- The running app does not watch project folders. A pull or a hand edit shows when the project is
  selected again.
- An older version does not read the file, and one left running during the move can write back a
  setting that was cleared since.
- To go back, restore `projects.json.bak`. Later changes are only in the project files.
