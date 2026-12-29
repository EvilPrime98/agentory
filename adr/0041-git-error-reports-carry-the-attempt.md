# Git error reports carry the attempt and the repository state

"Send to agent" on a failed git or GitHub operation used to send the button label and part of the
command output. The report now also holds what was attempted (command, branches), the repository
path and `git status` as it is after the failure.

- The path is there because the agent may start in a new worktree, which has neither the dirty
  files nor the half-finished merge behind the failure.
- The context is collected when the operation fails. When the button is clicked, the toast no
  longer knows the operation, and the selected project may have changed.
- Text written by third parties, such as the title or body of an existing pull request or issue,
  stays out: the prompt is submitted without review. The number is enough to look it up.
- Remote URLs and environment variables stay out, since they can hold tokens.
- Long parts keep their start and end, because git puts the reason first and hooks put it last.
  A toast that prints the error in its own text is not cut.
