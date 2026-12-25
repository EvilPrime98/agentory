# Session chimes play in the app

The sounds of the `donechime` npm package are on by default for sessions started in Agentory. The
`donechime` crate, in the same repository, ports its playback, and the app plays a cue when it
receives the event, instead of adding a hook that starts a process to play it.

- The app already gets every event, so a chime needs no Node, no PowerShell and no hook timeout.
- `PermissionRequest` reaches the app before Claude Code sends its `Notification`, so the
  needs-you cue is earlier. The `Notification` that follows, and the reminder of an idle session,
  stay silent.
- `StopFailure` is now a status event. A turn that died on an API error left the session shown as
  working.

The crate reads `~/.donechime.json` like the npm package, so both sound the same. The app has only
an on/off setting.

Someone who also has the global `donechime` hooks would hear both, so sessions start with
`DONECHIME_OFF` while chimes are on. Versions of the npm package up to 0.2.0 ignore it. With those,
the cooldown stamps shared in the temp folder still make an event sound once when both see it within
the cooldown, but a permission request can sound again when its later `Notification` arrives.
