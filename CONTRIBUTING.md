# Contributing to Termalith

Bug reports, ideas and pull requests are welcome. Everything in the
repository (code, comments, commits, pull requests, documentation) is in
English.

- **Bugs and ideas:** open an
  [issue](https://github.com/mehaskari/Termalith/issues). For a bug, add your
  system, the Termalith version, the steps, and if you like the text of
  **About → Diagnostic report…** (secrets are removed; read it before you
  post it).
- **Security problems:** report them privately, see
  [the security policy](.github/SECURITY.md).
- **Larger changes:** please open an issue first, so the direction is clear
  before you write the code.

## Set up

You need Git, Rust through `rustup` (the version in `rust-toolchain.toml` is
installed automatically), Node.js 24 or newer with Corepack, and the system
packages listed in
[Building and releasing](https://mehaskari.github.io/Termalith/releasing/#build-from-source).

```bash
git clone https://github.com/mehaskari/Termalith.git && cd Termalith
corepack pnpm install --frozen-lockfile
corepack pnpm dev                                    # run the app
corepack pnpm --filter @termalith/desktop dev        # UI only: http://localhost:1420/mock.html
```

## Where things are

| Path | What it is |
|---|---|
| `apps/desktop/src/` | The interface (React, TypeScript, xterm.js) |
| `apps/desktop/src-tauri/` | The Tauri shell: thin commands that check their input and call `app-core` |
| `crates/app-core/` | Sessions, connections, terminals, files, transfers, settings |
| `crates/protocol-*`, `terminal-pty`, `serial-console`, `remote-desktop`, … | One crate per protocol or platform topic |
| `crates/test-sshd/` | An SSH server inside the tests |
| `website/` | The website and the user guide (MkDocs) |

A new Tauri command is listed in three places, and a test checks that they
agree: `generate_handler!` in `src-tauri/src/lib.rs`, `src-tauri/build.rs`
and `src-tauri/capabilities/default.json`. A database change is a new entry
at the end of `MIGRATIONS` in `crates/app-core/src/migrations.rs`, with a
test; existing entries are never edited.

## Before you open a pull request

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
cargo deny check                                     # licenses, advisories, sources
corepack pnpm typecheck
corepack pnpm test
python3 scripts/check-docs.py --base origin/main
```

CI runs the same checks on macOS, Windows and Linux (x64 and ARM64), plus
tests against real servers (OpenSSH, xrdp, Xvnc, FTP, Mosh). Those skip on
your computer unless their `TERMALITH_TEST_*` variables are set; see
`.github/workflows/ci.yml`.

## Rules for changes

- One topic per pull request, against `main`, with tests for every change in
  behavior.
- **Documentation belongs to the change.** If users see a difference, update
  the guide (`website/docs/guide/`) and add an entry under *Unreleased* in
  `website/docs/changelog.md`. CI checks this; details:
  [Keeping the documentation current](https://mehaskari.github.io/Termalith/releasing/#keeping-the-documentation-current).
- Never weaken the checks of host keys and certificates. Passwords and keys
  must not reach logs, command lines, the database or exports.
- The interface never sends command lines to the backend, only ids and
  checked values.
- No literal passwords or keys in tests: create random ones for each run.
- New dependencies need a license that `cargo deny check` accepts (no GPL)
  and active maintenance. After a dependency change run
  `scripts/third-party-licenses.sh`.
- GitHub Actions are pinned to commit SHAs.
- Do not copy code or pictures from proprietary products.

Termalith is [MIT licensed](LICENSE); contributions are accepted under the
same license.
