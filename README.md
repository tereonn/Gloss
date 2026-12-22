# gloss

Code review for AI coding agents, in the terminal or in a window.

An agent makes dozens of edits in a session. gloss records its work turn by
turn, lets you comment on any line, and gets the agent to answer next to that
line — with words or with the edit that fixes it. Comments live outside the
source, so the code stays clean.

![Reviewing an iteration: its diff, the dialogs on it](assets/review.png)

![The same in the window](assets/review-window.png)

Works with [Claude Code](https://claude.com/claude-code) and
[Codex](https://github.com/openai/codex).

## What it does

- **Iterations.** Every turn of the agent becomes an iteration with the diff
  it made. Review one, or a range of them, and mark files reviewed.
- **Dialogs on lines.** Select lines, write what is wrong. The agent reads
  the dialog, fixes the code and replies in the thread; its edits are
  attached to the dialog.
- **Tours.** Ask the agent for a tour of how something works, and it lays out
  stops in the code, one call leading to the next, each with a note above
  its lines.

![A dialog: the reviewer asks, the agent answers on the line](assets/dialog.png)

![The dialog in the window](assets/dialog-window.png)

![A tour: a route through the calls, the note above the stop](assets/tour.png)

![The tour in the window](assets/tour-window.png)

## Install

**macOS and Linux:**

```bash
curl -fsSL https://raw.githubusercontent.com/tereonn/Gloss/main/install.sh | sh
```

It puts `gloss` in `~/.local/bin` and adds that directory to `PATH` in your
shell's startup file.

**Windows**, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/tereonn/Gloss/main/install.ps1 | iex
```

It puts `gloss.exe` in `%LOCALAPPDATA%\Programs\gloss` and adds that directory
to your `PATH`; no administrator rights are needed.

Open a new terminal afterwards. Both scripts install the latest release and
check its SHA-256; set `GLOSS_VERSION` (e.g. `v0.1.0`) for another one, or
`GLOSS_INSTALL_DIR` for another directory.

To update, run `gloss update`: it replaces itself, and the window when it is
installed, with the latest release. The review asks GitHub once a day whether
there is one, and says so in the status line.

Ready builds are for Linux x86_64, Windows x86_64 and macOS on Apple Silicon;
they are also on the [Releases](https://github.com/tereonn/Gloss/releases)
page. Anywhere else, build from source with Rust:

```bash
cargo install --locked --git https://github.com/tereonn/Gloss gloss
```

### The window

`gloss gui` opens the review in a window instead of the terminal. The first
time, it offers to download the window, `gloss-gui`, of the same version as
gloss from the releases, checks its SHA-256 and puts it next to `gloss`;
`gloss update` then updates both. Run it from a terminal: the window finds the
agent in its `PATH`. The terminal is free again at once, and the window stays
open when the terminal is closed. `gloss gui <folder>` opens another project.
What the window says once it is open goes to `~/.cache/gloss/gui.log`
(`%USERPROFILE%\AppData\Local\gloss\gui.log` on Windows).

On Linux the window needs WebKitGTK 4.1: `sudo apt install libwebkit2gtk-4.1-0`
on Ubuntu and Debian, `sudo dnf install webkit2gtk4.1` on Fedora. On Windows it
needs WebView2, which comes with Windows 11 and current Windows 10; otherwise
install it from https://developer.microsoft.com/microsoft-edge/webview2/.

Ready builds of the window are for the same systems as gloss. Anywhere else,
build it from a clone: `npm ci && npm run build` in `crates/gloss-gui/web`,
then `cargo build --release --locked -p gloss-gui`, and put
`target/release/gloss-gui` next to `gloss`.

## Quick start

1. In the root of your project, connect gloss to your agent:

   ```bash
   gloss init
   ```

   It asks which agent and registers its hooks. gloss keeps its history in
   `.gloss/` there.

2. Work with the agent as usual. Every turn is recorded; at the start of its
   session gloss tells the agent how to answer dialogs and lay out tours.

3. Review:

   ```bash
   gloss
   ```

   or, in a window (see [The window](#the-window)):

   ```bash
   gloss gui
   ```

To disconnect gloss and delete its history, run `gloss remove` in the
project root.

### Choosing which files gloss follows

gloss follows every file git does not ignore. To leave some out, run

```bash
gloss manager
```

It shows the files as a tree, with how much the history keeps of each. `Space`
leaves a file or a directory out, or brings it back. The rules are kept in
`.gloss/glossignore`, in the syntax of `.gitignore`, so you can write them by
hand too.

Leaving a directory out does not delete what is already recorded. `d` does: it
deletes the whole history of the selected file or directory, with the dialogs on
it, after a warning. That cannot be undone; the files themselves stay. Do it
while the agent is not working.

### Sending dialogs from the review

The agent sees the dialogs that wait for it whenever you write to it. Or press
`a` in the review: gloss starts the agent itself, in a conversation of its own,
and the agent answers them all. `a` again stops it, or opens its question when
it asks for a permission.

For that gloss needs an adapter: a program that lets it talk to your agent over
the [Agent Client Protocol](https://agentclientprotocol.com). Neither Claude Code
nor Codex speaks the protocol itself; the adapters come from the project behind
it, governed by Zed and JetBrains. Install the one for your agent once, with
[Node.js](https://nodejs.org) 22 or later.

[Claude Code](https://github.com/agentclientprotocol/claude-agent-acp):

```bash
npm install -g @agentclientprotocol/claude-agent-acp
```

[Codex](https://github.com/agentclientprotocol/codex-acp):

```bash
npm install -g @agentclientprotocol/codex-acp
```

Without Node.js, the adapter for Claude Code is also a ready program, about
200 MB: download the archive for your system from its
[Releases](https://github.com/agentclientprotocol/claude-agent-acp/releases),
keep both files of it in one directory, and add that directory to your `PATH`.

The agent works with your login, settings and permissions, as it does in the
terminal.

## Keys

| Key | What it does |
| --- | --- |
| `1` `2` `3` `4` | iterations, files, lines, dialogs |
| `Tab` / `Shift-Tab`, `l` / `h` | next / previous column |
| `j` `k` | move in the column |
| `Space` | in files: mark reviewed; in lines: diff or the whole file |
| `v` | select lines, or a range of iterations |
| `Enter` | open the dialog, or start one on the selected lines |
| `T` | tours instead of dialogs |
| `a` | send the waiting dialogs to the agent |
| `?` | every key |
| `q q` | leave |

## License

[MIT](LICENSE)
