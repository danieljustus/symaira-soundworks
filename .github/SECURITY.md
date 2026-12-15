# Security policy

Symaira Soundworks is in early development. Fixes go into the next release; older releases are
not patched.

## Reporting a vulnerability

Please do not open a public issue. Report it privately through GitHub:
[report a vulnerability](https://github.com/danieljustus/symaira-soundworks/security/advisories/new).
Say what is affected, which version (`symsound version`) and how to reproduce it. You will get an
answer within a few days, and details stay private until a fixed release is out.

## Scope

- `symsound`, the model worker and the app, built from this repository or taken from a release
  disk image.
- Files the tool reads from elsewhere: voice files (`.symvoice`), documents passed to `import`,
  sound lists, and script folders with their workspace (`<name>.symsound/`). A crafted file or
  folder must not write or remove anything outside the voice library or the output folder; a
  workspace that holds a link is refused.
- Keys: the configuration holds only references to secrets (Keychain, environment variable,
  secret store), never a key itself. A path that leaks a key into a file, a log or a clip is a
  vulnerability.

Not in scope: the models themselves (VoxCPM2, Stable Audio, the listeners and the aligner) and the
cloud services a configuration may name.
