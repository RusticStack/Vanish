
/** What a thread waits for from the user. */
export type Attention = "approval" | "question";

/** The outcome of a pull request's checks. */
export type Checks = "passing" | "failing" | "pending";

/** One server and how its connection stands. */
export interface Connection {
  /** The app's own name for it, stable across restarts. */
  server: string;
  /** The name people see. */
  label: string;
  /** Whether commands reach it now. */
  connected: boolean;
  /** The line that says how it stands. */
  text: string;
  /** The version the server runs, when it is not the app's. */
  otherVersion?: string | null;
}

/** How a list differs from what TSX has. */
export interface ListChange {
  /** Applied one after another. */
  splices: (Splice)[];
  /** Keys that stay and whose row reads differently. */
  changed: (string)[];
}


/** A folder that agents work in. */
export interface Project {
  /** The server it is on. */
  server: string;
  /** Its id on that server. */
  id: string;
  /** The name people see. */
  title: string;
  /** The folder on that server. */
  path: string;
}

/** Whose agent a thread runs. */
export type Provider = "claude" | "codex" | "antigravity";

/** A pull request linked to a thread. */
export interface PullRequestState {
  /** Its number on GitHub. */
  number: number;
  /** Where it stands. */
  state: PullRequestStatus;
  /** Null when the repository has none, or they no longer matter. */
  checks?: Checks | null;
  /** Its address on GitHub. */
  url: string;
}

/** Where a pull request stands. */
export type PullRequestStatus = "draft" | "open" | "merged" | "closed";

/** Keys put in place of others. */
export interface Splice {
  /** Where, after the splices before this one. */
  at: number;
  /** How many keys go. */
  removed: number;
  /** The keys that come. */
  keys: (string)[];
}

/** What the app learns as it starts. */
export interface StartReport {
  /** The run before this one did not end normally. */
  uncleanEnd: boolean;
}

/** A thread as lists and titles show it. */
export interface Thread {
  /** The server it is on. */
  server: string;
  /** Its id on that server. */
  id: string;
  /** Null for a chat that belongs to no project. */
  projectId?: string | null;
  /** Its name. */
  title: string;
  /** Whose agent it runs; null while the server has not said. */
  provider?: Provider | null;
  /** What it is doing. */
  status: ThreadStatus;
  /** The git branch it works on. */
  branch?: string | null;
  /** Epoch milliseconds. */
  updatedAt: number;
  /** Kept at the top. */
  pinned: boolean;
  /** Finished and put away. */
  settled: boolean;
  /** Finished since it was last looked at. */
  unread: boolean;
  /** What it waits for from the user. */
  attention?: Attention | null;
  /** The pull request linked to it. */
  pullRequest?: PullRequestState | null;
  /** The key of the thread in which it goes on on another computer, once that one is here. */
  movedTo?: string | null;
}

/** What a thread is doing. */
export type ThreadStatus = "idle" | "running" | "failed" | "done";

/** The servers the app is connected to. */
export interface ConnectionsModule {
  /** Every server. */
  now(): (Connection)[];
  /** Hears every later state. */
  onChange(listener: (connections: (Connection)[]) => void): () => void;
  /** Tries again at once instead of waiting for the next attempt. */
  retry(server: string): void;
}

/** The servers the app is connected to. */


/** The local log of starts, ends and crashes. */
export interface DiagnosticsModule {
  /** Records the start of the app and says how the last run ended. Call it once; further calls in one process (a reload) report a clean end. */
  start(version: string): StartReport;
  /** Opens the log in the system's app for it. From Rust, because TSX may only open files under a declared folder. */
  openLog(): void;
  /** Records a normal end and why it happens. */
  ended(reason: string): void;
  /** Adds a short line of the app's own words. Never pass text from a chat. */
  note(line: string): void;
}

/** The local log of starts, ends and crashes. */


/** The client behind the app: starting it, running it, ending it. */
export interface LiveModule {
  /** Whether the app shows invented data: with `VANISH_FIXTURES=1`, and in tests that name no server. */
  fixtures(): boolean;
  /** Starts the client and connects. Call it before anything else, so that the threads of the last run are read while the app's screens load. */
  start(): void;
  /** Delivers changes for as long as the app runs. Call it once and do not wait for it. */
  run(): Promise<void>;
  /** Saves what the next start shows first and closes the connections. */
  stop(): void;
}

/** The client behind the app: starting it, running it, ending it. */


/** The projects of every server. */
export interface ProjectsModule {
  /** Every project, in the server's order. */
  now(): (Project)[];
  /** Hears every later state. */
  onChange(listener: (projects: (Project)[]) => void): () => void;
}

/** The projects of every server. */


/** The threads of every server. A key is `server/thread`. */
export interface ThreadsModule {
  /** The key of every thread that is not archived and not a subagent's. */
  keys(): (string)[];
  /** One thread, or null when it is not in the list. */
  row(key: string): Thread | null;
  /** Hears how the list changes. */
  onChange(listener: (change: ListChange) => void): () => void;
  /** How many threads wait for the user or have something unread. */
  waiting(): number;
  /** Hears when that number changes. */
  onWaiting(listener: (count: number) => void): () => void;
  /** Renames a thread. The list shows the name at once and takes it back when this fails. */
  rename(server: string, thread: string, title: string): Promise<void>;
  /** Notes that the user has seen what the thread did. */
  markRead(server: string, thread: string): void;
  /** Deletes a thread and its history. */
  delete(server: string, thread: string): Promise<void>;
}

