# Changelog

<!-- The section of a version is the text of its GitHub release: the heading is the version
alone, and a paragraph or a list item takes one line, since GitHub breaks lines there. -->

## 0.4.0

The history of 0.3 is read as it is: there is nothing to do before you update from it.

### New

- `gloss manager` shows the files of the project as a tree, with how much the history keeps of each. `Space` leaves a file or a directory out, or brings it back; the rules are kept in `.gloss/glossignore`. `d` deletes the whole history of a file or a directory, after a warning, shows how far it is, and the database gets smaller. See [the README](https://github.com/tereonn/Gloss#choosing-which-files-gloss-follows).
- The messages of a dialog scroll in its window: `↑` and `↓` by a row, `Ctrl-U` and `Ctrl-D` by more.

### Changed

- In the window of a dialog `Tab` and `Shift-Tab` pick a message of yours to edit; before it was `↑` and `↓`.
- The agent makes a tour only when you ask for one or agree to one it offered, not for every question about the code.

### Fixed

- What changed while the agent was not working, such as a switch of the git branch, no longer gets into the diff of its next turn.
- The window of a dialog opened from the list of dialogs shows the lines of code the dialog is about.
- The list of iterations keeps its columns aligned, also when there are more than 999.

## 0.3.1

### Fixed

- Razor files are coloured, `.razor` and `.cshtml`.
- C# files keep their colours after a raw string (`"""`): what is in it is no longer read as code.
- In a tour the next stop is in sight under the selected one, so that you see whether there is more to go.
- The code keeps a little space from the frame on its right.

## 0.3.0

The history of 0.2.0 is read as it is: there is nothing to do before you update from it.

### New

- The list of changed files shows the name of a file first and its directory after it, so that long paths no longer hide the names. Under each file it tells how many lines are added and removed.
- The view of the whole file shows the removed lines too: it is the same diff, with everything around it.
- `gloss init` shows how far it is while it goes through the files of a large project.
- More languages are coloured, TypeScript and TOML among them, and Rust is coloured right: `fn` stands out as the other keywords do.

### Fixed

- `t` on a dialog carried over to a later iteration puts the cursor on the lines the dialog was started on.
- `t` on a dialog started on a range of iterations no longer says "no file changed" when there is a change to show.
- The question "Stop the agent?" goes away once the agent is done.
- An answer of the agent no longer gets into an iteration that was closed at the same moment.
- A tour no longer refuses the right lines of a file that has lone carriage returns in it.

## 0.2.0

**Before you update:** once 0.2.0 has opened the history of a project, an older gloss can no longer open it.

### New

- Send the waiting dialogs to the agent from the review: press `a`. gloss starts the agent itself, in a conversation of its own, and shows its permission questions in the review. This needs an adapter for your agent, see [the README](https://github.com/tereonn/Gloss#sending-dialogs-from-the-review). Tried with Claude Code; the adapter for Codex has not been tried yet.
- Removed and added lines have a red and a green background, and the words that changed stand out in them.
- The message window shows the lines of code the dialog is about.

### Faster

- Files open at once, also large ones: the code is coloured in the background, ahead of time for all files of the iteration.

## 0.1.2

- `gloss update` replaces gloss with the latest release.
- The review tells in the status line when a later version is out. It asks GitHub once a day at most.

## 0.1.1

- Install scripts for macOS, Linux and Windows.
- Long lines wrap instead of running off the edge.
- Switching between the diff and the whole file keeps the cursor on its line.
- Three lines stay in sight above and below the cursor when scrolling.

## 0.1.0

The first release: the agent's work turn by turn, dialogs on lines of code, and code tours, in the terminal.
