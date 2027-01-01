export type Attention = "approval" | "question";

export type Checks = "passing" | "failing" | "pending";

export interface Connection {
  server: string;
  label: string;
  connected: boolean;
  text: string;
  otherVersion?: string | null;
  canUpdate: boolean;
}

export interface ListChange {
  splices: (Splice)[];
  changed: (string)[];
}


export interface Project {
  server: string;
  id: string;
  title: string;
  path: string;
}

export type Provider = "claude" | "codex" | "antigravity" | "devin" | "grok";

export interface PullRequestState {
  number: number;
  state: PullRequestStatus;
  checks?: Checks | null;
  url: string;
}

export type PullRequestStatus = "draft" | "open" | "merged" | "closed";

interface Splice {
  at: number;
  removed: number;
  keys: (string)[];
}

interface StartReport {
  uncleanEnd: boolean;
}

export interface Thread {
  server: string;
  id: string;
  projectId?: string | null;
  title: string;
  provider?: Provider | null;
  status: ThreadStatus;
  branch?: string | null;
  updatedAt: number;
  pinned: boolean;
  settled: boolean;
  unread: boolean;
  attention?: Attention | null;
  pullRequest?: PullRequestState | null;
  movedTo?: string | null;
}

export type ThreadStatus = "idle" | "running" | "failed" | "done";

export interface ConnectionsModule {
  now(): (Connection)[];
  onChange(listener: (connections: (Connection)[]) => void): () => void;
  retry(server: string): void;
  update(server: string): Promise<void>;
}



export interface DiagnosticsModule {
  start(version: string): StartReport;
  openLog(): void;
  ended(reason: string): void;
  note(line: string): void;
}



export interface LiveModule {
  fixtures(): boolean;
  start(): void;
  run(): Promise<void>;
  stop(): void;
}



export interface ProjectsModule {
  now(): (Project)[];
  onChange(listener: (projects: (Project)[]) => void): () => void;
}



export interface ThreadsModule {
  keys(): (string)[];
  row(key: string): Thread | null;
  onChange(listener: (change: ListChange) => void): () => void;
  waiting(): number;
  onWaiting(listener: (count: number) => void): () => void;
  rename(server: string, thread: string, title: string): Promise<void>;
  markRead(server: string, thread: string): void;
  delete(server: string, thread: string): Promise<void>;
}

