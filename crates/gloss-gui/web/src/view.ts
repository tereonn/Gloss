// What Rust tells the page and what the page tells back, as src/view.rs of gloss-gui puts it: the
// pictures of the review and the manager, and the actions of the person.
//
// Hides the form of a picture: the names of its sections and of their fields. A field written
// `?: undefined` is not sent; it is there so that the page may ask for it of any kind of a section.

/** Is what comes over the channel: a picture, or that the work is over and none comes any more. */
export type Picture = { stopped: true; done?: undefined; parts?: undefined } | Changed;

/** Is a picture: the sections that changed since the last one, and the last done action. */
export interface Changed {
  stopped?: undefined;
  /** Is the number of the last action that is done. */
  done: number;
  parts: Partial<Parts>;
}

/** Is every section of a picture by its name. */
export interface Parts {
  app: App;
  focus: Column;
  iterations: Iterations;
  files: Files;
  tabs: Tabs;
  right: Right;
  edit: Edit | null;
  threads: Thread[];
  drafts: Draft[];
  window: Popup | null;
  field: Field | null;
  status: Status;
  lines: Lines;
  colours: Colours;
  place: Place;
  tree: Tree;
  /** Is the node of the tree that is selected. */
  node: number | null;
  warning: Warning | null;
  /** Is how many files are deleted from the history and how many there are, while it goes on. */
  deleting: [number, number] | null;
}

/** Is the first and the last of what is selected, counted from 0. */
export type Ends = [number, number];

// ---- The window ----

/** Is what is on top in the window. */
export type View =
  "review" | "manager" | "closed" | "looking" | "deleting" | "shrinking" | "leaving";

export interface App {
  view: View;
  /** Is where the project was looked for. */
  folder: string;
  /** Is why no project is open. */
  why: string | null;
  /** Is the error that stands over everything. */
  error: string | null;
}

/** Is a column of the review. */
export type Column = "iterations" | "files" | "lines" | "right";

// ---- The columns ----

export interface Iterations {
  session: string;
  /** Is what the agent is doing. */
  agent: string | null;
  empty: string;
  selected: Ends | null;
  /** Is whether a range of iterations is selected. */
  range: boolean;
  rows: IterationRow[];
}

export interface IterationRow {
  id: number;
  number: number;
  files: string;
  reviewed: boolean;
  /** Is how many dialogs are open in it. */
  open: number;
}

export interface Files {
  selected: number | null;
  /** Is the iteration the files are of; null over a range. */
  iteration: number | null;
  rows: FileRow[];
}

export interface FileRow {
  id: number;
  letter: string;
  name: string;
  dir: string;
  /** Is how many lines are added and removed; null while it is not known. */
  added: number | null;
  removed: number | null;
  reviewed: boolean;
}

/** Returns the path of the file of `row` from the root of the project: its folder and name. */
export function pathOf({ dir, name }: FileRow): string {
  return dir ? `${dir}/${name}` : name;
}

/** Is the numbers on the tabs of the right column, and whether there are new tours. */
export interface Tabs {
  dialogs: number;
  tours: number;
  new: boolean;
}

/** Is the right column: the dialogs, also while the edits of one are shown; the tours, or the tour it is in. */
export type Right = Dialogs | Tours | Tour;

export interface Dialogs {
  kind: "dialogs";
  /** Is whether the closed ones are shown. */
  closed: boolean;
  /** Is the drafts of new dialogs of the selected iterations. */
  drafts: DraftRow[];
  empty: string;
  selected: number | null;
  rows: DialogRow[];
  tour?: undefined;
}

export interface DialogRow {
  id: number;
  open: boolean;
  place: string;
  messages: number;
  from: string | null;
  first: string | null;
  /** Is whether a draft of a reply lies in it. */
  draft: boolean;
  /** Is whether it waits for the agent. */
  waits: boolean;
  /** Is whether the agent edited anything for it: only then are its edits shown. */
  edits: boolean;
}

export interface DraftRow {
  id: number;
  place: string;
  first: string;
}

/** Is the bar of the edits of a dialog above the lines. */
export interface Edit {
  title: string;
  /** Is the words of the button that goes back; null without an iteration to name. */
  back: string | null;
  selected: number | null;
  rows: { id: number; file: string }[];
}

export interface Tours {
  kind: "tours";
  empty: string;
  selected: number | null;
  rows: TourRow[];
  tour?: undefined;
}

export interface TourRow {
  id: number;
  new: boolean;
  /** Is the iteration of the tour. */
  number: string | null;
  question: string;
  count: string;
}

export interface Tour {
  kind: "tour";
  tour: number;
  new: boolean;
  number: string | null;
  question: string;
  /** Is whether its stops are a route, not a set. */
  ordered: boolean;
  selected: number | null;
  rows: Stop[];
  empty?: undefined;
}

/** Is a stop of a tour: it has no id but its place. */
export interface Stop {
  place: string;
  note: string | null;
  id?: undefined;
}

// ---- Among the lines ----

/** Is a dialog of the shown file, drawn under its last line. */
export interface Thread {
  dialog: number;
  /** Is its shown lines; null when it has none, and it stands at the start of the file. */
  lines: Ends | null;
  place: string;
  from: string | null;
  /** Is what it waits for, in words. */
  state: string | null;
  open: boolean;
  /** Is whether its lines were removed in the diff. */
  outdated: boolean;
  feed: Entry[];
}

/** Is what a thread has: the messages, and the edits nobody answered. */
export type Entry = AgentMessage | ReviewerMessage | Unanswered;

export interface AgentMessage {
  id: number;
  who: string;
  text: string;
  /** Is "Edited in #N:" when the answer came with an edit. */
  edited: string | null;
  files: EditFile[];
  about?: undefined;
  editable?: undefined;
  editing?: undefined;
  unanswered?: undefined;
}

export interface ReviewerMessage {
  id: number;
  who: string;
  text: string;
  about: string | null;
  editable: boolean;
  /** Is whether it is being edited: the field stands in its place. */
  editing: boolean;
  edited?: undefined;
  files?: undefined;
  unanswered?: undefined;
}

/** Is that the agent took the dialog and did not answer, with what it edited. */
export interface Unanswered {
  unanswered: string;
  files: EditFile[];
  id?: undefined;
  text?: undefined;
  editing?: undefined;
}

/** Is a file of an edit: the row of the edits of the dialog it opens. */
export interface EditFile {
  id: number;
  name: string;
}

/** Is a draft of the selected iterations. */
export interface Draft {
  id: number;
  /** Is its dialog; null for a new one. */
  dialog: number | null;
  /** Is the lines of a new one on this file. */
  lines: Ends | null;
}

// ---- The windows ----

/** Is the window over the columns, or the input of a dialog among the lines. */
export type Popup = DialogWindow | SessionsWindow | PermissionWindow | HelpWindow;

export interface DialogWindow {
  kind: "dialog";
  /** Is the title of a new one, or what of an edit a reply is about. */
  title: string | null;
  /** Is the dialog; null for a new one. */
  dialog: number | null;
  open: boolean | null;
  /** Is where it stands: under the lines of a new one, at the end of the thread, in place of a message. */
  at: "lines" | "thread" | "message";
  /** Is that the agent took the dialog. */
  taken: string | null;
  /** Is the shown lines it is about; null when it stands at the start of the file. */
  lines: Ends | null;
  label: string | null;
  editing: boolean;
  /** Is the question about deleting a message. */
  confirm: string | null;
  under?: undefined;
  asked?: undefined;
  rows?: undefined;
  choices?: undefined;
  selected?: undefined;
}

export interface SessionsWindow {
  kind: "sessions";
  selected: number | null;
  /** Is whether a new session is being named. */
  naming: boolean;
  confirm: string | null;
  rows: SessionRow[];
  under?: undefined;
  title?: undefined;
  dialog?: undefined;
  asked?: undefined;
  choices?: undefined;
  lines?: undefined;
  at?: undefined;
}

export interface SessionRow {
  id: number;
  name: string;
  mark: string | null;
  active: boolean;
  deletable: boolean;
}

/** Is the question of the agent whether it may do something. */
export interface PermissionWindow {
  kind: "permission";
  title: string;
  /** Is the number of the question. */
  asked: number;
  details: string[];
  choices: string[];
  selected: number;
  /** Is the input of a dialog under it, which stays. */
  under?: DialogWindow | null;
  dialog?: undefined;
  rows?: undefined;
  lines?: undefined;
  confirm?: undefined;
  at?: undefined;
}

export interface HelpWindow {
  kind: "help";
  sections: HelpSection[];
  /** Is the input of a dialog under it, which stays. */
  under?: DialogWindow | null;
  title?: undefined;
  dialog?: undefined;
  asked?: undefined;
  rows?: undefined;
  choices?: undefined;
  selected?: undefined;
  lines?: undefined;
  confirm?: undefined;
  at?: undefined;
}

/** Is a section of the help: keys and what they do; a row without keys is a note. */
export interface HelpSection {
  title: string;
  rows: [string, string][];
}

/** Is the input the person writes in, and its number: another number is another text. */
export interface Field {
  of: "message" | "session";
  number: number;
  text: string;
}

// ---- Below the columns ----

export interface Status {
  question: Question | null;
  notice: string | null;
  agent: Agent;
  /** Is what can be written on the selected lines; null when nothing, and `why` says why. */
  here: "new" | "dialog" | "edit" | null;
  why: string | null;
  /** Is the dialog that is on the selected lines already. */
  taken: number | null;
  parts: { kind: "asks" | "new_tours" | "footprint" | "later"; text: string }[];
}

/** Is the button of the agent and its pill: each promises its own. */
export interface Agent {
  does: "stop" | "send";
  text: string;
  /** Is what the agent is doing; null when nobody works. */
  pill: string | null;
  pill_does: "answer" | null;
  /** Is which dialogs the agent was given, and for how long it works. */
  given: string | null;
  /** Is why the button of the agent can not be pressed; null when it can. */
  off: string | null;
}

export interface Question {
  id: number;
  /** Is where it stands: a sheet over the window, or a popup by its button. */
  kind: "leave" | "stop" | "abandon" | "delete_tour";
  text: string;
  yes: string;
  no: string;
  /** Is whether it asks to leave. */
  closing: boolean;
}

// ---- The lines of the file ----

/** Is the lines once for each version of them. */
export interface Lines {
  version: number;
  file: number | null;
  view: "diff" | "file";
  rows: Row[];
}

/**
 * Is a shown line: a note or the head of a hunk with its text; one that did not change with its
 * numbers before and after; a removed or an added one with its number, and the words that differ.
 */
export type Row =
  | ["n", string]
  | ["@", string]
  | [" ", number, number, string]
  | ["-", number, string, Ends[]?]
  | ["+", number, string, Ends[]?];

/** Is the colours the page did not have, by the index of the line. */
export interface Colours {
  version: number;
  rows: Record<string, Piece[]>;
}

/** Is a piece of code: its kind, "" for none, and how long it is in UTF-16. */
export type Piece = ["k" | "t" | "s" | "c" | "m" | "", number];

/** Is where the reviewer is among the lines. */
export interface Place {
  version: number;
  title: string;
  /** Is whether the views can be switched and dialogs started: not in a tour. */
  views: boolean;
  cursor: number;
  selection: Ends | null;
  chosen: Ends | null;
  /** Is the note of the stop of a tour, above its line. */
  note: { line: number; text: string } | null;
  /** Is the lines with dialogs: from, to, and whether one of them is open. */
  marks: [number, number, "open" | "closed"][];
}

// ---- The manager ----

export interface Tree {
  title: string;
  rows: TreeRow[];
}

export interface TreeRow {
  node: number;
  depth: number;
  name: string;
  dir: boolean;
  open: boolean;
  mark: "all" | "part" | "none";
  files: string;
  kept: string;
}

export interface Warning {
  text: string;
  /** Is the button offered. */
  button: "keep" | "delete";
}

// ---- What the page tells back ----

/**
 * Is an action of the person: `do` names it, and it has those of the other fields that View::read
 * in view.rs reads for it.
 */
export interface Action {
  do: string;
  key?: string;
  path?: string;
  question?: number;
  yes?: boolean;
  text?: string;
  does?: string;
  column?: string | undefined;
  iteration?: number;
  file?: number;
  on?: boolean;
  version?: number | null;
  line?: number | null;
  view?: string;
  dialog?: number;
  open?: boolean;
  edit?: number;
  tour?: number;
  stop?: number;
  field?: number;
  earlier?: boolean;
  message?: number;
  session?: number | undefined;
  choice?: number;
  asked?: number;
  node?: number;
  button?: string;
  draft?: number;
  /** Is, for a key, whether it was pressed out of the input of a dialog and its thread. */
  beside?: boolean;
}

/** Is an action as it is sent, with its number. */
export interface Sent extends Action {
  id: number;
}

// ---- Tauri ----

/** Is the channel the pictures come over. */
export interface Channel<T> {
  onmessage: (message: T) => void;
}

/** Is what the page uses of the global API of Tauri. */
interface Core {
  /** Runs a command of src/main.rs; it fails with what went wrong, in words. */
  invoke: {
    (command: "start", args: { pictures: Channel<Picture> }): Promise<null>;
    (command: "act", args: { action: Sent }): Promise<null>;
  };
  Channel: new <T>() => Channel<T>;
}

declare global {
  interface Window {
    __TAURI__: { core: Core };
  }
}
