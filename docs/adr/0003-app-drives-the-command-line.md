# 0003: The app is a client of the command line

## Context

The product needs a command line and an app. Two implementations of the same logic drift
apart, and linking Rust into Swift would need `unsafe` on the Rust side.

## Decision

The app starts `symsound --json` for everything it does and reads the workspace files the tool
writes (`timeline.json`, `mix.pk`, `mix.wav`). An edit in the app is one `symsound edit` on
the script file, followed by a layout of the chapter. The app holds no script logic.

The app is not sandboxed. The tool writes its workspace next to the script, keeps voices under
`~/.config/symsound` and starts the model worker; a sandbox would allow none of that without
asking for each folder. The hardened runtime stays on.

## Consequences

- Anything the app can do can be scripted, and the other way round.
- Each edit costs two starts of the tool, edit and layout: half a second for the 27 s demo
  chapter. A layout writes the mix of the chapter again, so long chapters take longer.
- The app cannot go to the Mac App Store as it is.
- The app finds the tool in its bundle, in `~/.local/bin` or through Homebrew, or at the path
  set in Settings. A tool built by the user is not signed by a developer and is accepted.
