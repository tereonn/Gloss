# Changelog

<!-- The section of a version is the text of its GitHub release: the heading is the version
alone, and a paragraph or a list item takes one line, since GitHub breaks lines there. -->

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
