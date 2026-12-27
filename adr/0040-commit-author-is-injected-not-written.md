# The commit author is injected, not written

A project's commit author is saved in the projects file and passed to its processes as `user.name`
and `user.email` through git's `GIT_CONFIG_*` variables, next to the chosen account's credential
helper. No git config file is written.

- Writing `.git/config` would change a file the user owns, could overwrite a value they set, and
  would need cleanup when the setting or the project is removed.
- `GIT_AUTHOR_*` and `GIT_COMMITTER_*` would also beat `git -c user.name=…`, which breaks scripts
  and test suites that set their own author inside a session.

The limits that follow:

- Commits made outside Agentory, in an external editor or terminal, keep git's own author.
- A session started before a change keeps the old author until it is restarted.
- `author.*` and `committer.*` config, and inherited `GIT_AUTHOR_*` and `GIT_COMMITTER_*`
  variables, still win over the saved author.
- The saved author also wins over `user.*` in the config of any other repo used from a session.
- Commit signing still uses the machine's key, which may not match the saved email.
- A merge made on GitHub carries the account's identity.
- A version of the app without this field drops it the next time it saves the projects file.
