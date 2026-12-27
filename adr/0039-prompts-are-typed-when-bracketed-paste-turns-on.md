# Prompts are typed when bracketed paste turns on

A prompt for a new session is typed into its terminal as soon as the program there turns on
bracketed paste, which Claude Code does once it reads its input. It used to wait a fixed 2.5 s,
which is now only the limit for a terminal that never turns it on.

- With Claude Code 2.1.358 on Windows 11, bracketed paste turned on about 0.3 s after process
  start and the input box was drawn some 30 ms later. Text sent in between was kept.
- With several sessions starting at once it took up to 1.6 s, so a shorter fixed delay would
  still be a guess.

The prompt is not a command-line argument:

- `claude -- "<prompt>"` only covers prompts that are submitted, so typing would still be needed.
- An npm install runs through `claude.cmd`, so it starts with `cmd.exe /c`, where characters in a
  GitHub issue title could run as commands.
- Custom Claude commands would have to forward the argument.

Enter still follows the text by 400 ms. A 1.6 kB prompt was not submitted with Enter after
150 ms: it stayed in the input box as pasted text.

The limit that follows: a dialog that Claude Code opens at startup gets the text and Enter, as it
could before, with less time for the user to answer first.
