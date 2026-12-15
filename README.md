# gloss

Code review for AI coding agents. gloss records the agent's work turn by turn
and keeps the reviewer's line-level threads and code tours outside the source,
in a terminal UI.

Works with Claude Code and Codex.

## Install

Download the archive for your system from
[Releases](../../releases), unpack it and put `gloss` (`gloss.exe` on Windows)
on your `PATH`.

Or build from source with Rust:

```bash
cargo install --locked --path crates/gloss
```

## Use

In the root of your project:

```bash
gloss init
```

It asks which agent to connect and registers its hooks. From then on every turn
of the agent is recorded as an iteration.

To review, run `gloss` in the project. Move with `j`/`k`, switch columns with
`1`–`4`, and press `?` for every key.

The agent reads and answers the reviewer with `gloss dialog` and points at code
with `gloss tour`; gloss tells it how when its session starts.

To disconnect gloss and delete its history:

```bash
gloss remove
```

## License

MIT
