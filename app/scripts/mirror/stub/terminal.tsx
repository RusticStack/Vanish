// Terminals that answer a few words, as `src/terminal.rs` does with invented data: echo, exit
// [code], sleep, clear. Plain lines of text; how the real one draws is seen in the real build.
import { effect, keymap, signal, Text, untracked, View } from "nsh";
import { Input } from "nsh/base";

/** One terminal of a chat, as its server lists it. */
export interface TerminalInfo {
  id: string;
  /** What runs in it, else its name. */
  label: string;
  /** Its shell is there. */
  running: boolean;
  /** The shell runs something. */
  busy: boolean;
  exitCode: number | null;
}

export interface TerminalListing {
  /** Another one after the server started anew. */
  run: string;
  terminals: TerminalInfo[];
}

export interface TerminalState {
  status: "connecting" | "starting" | "running" | "exited" | "closed" | "failed";
  exitCode: number | null;
  signal: number | null;
  /** What went wrong, for the user. */
  message: string | null;
}

export interface TerminalFind {
  /** From 1, the newest; 0 without matches. */
  current: number;
  count: number;
}

export interface TerminalLink {
  kind: "web" | "file";
  target: string;
  line: number | null;
  column: number | null;
}

export interface TerminalExcerpt {
  text: string;
  firstLine: number;
  lastLine: number;
}

export interface TerminalCommand {
  text: string;
  action: boolean;
  stopOnSettle: boolean;
}

export interface TerminalHeld {
  ctrl: boolean;
  alt: boolean;
}

export interface TerminalViewRef {
  focus(): void;
  typeText(text: string): void;
  pressKey(key: string): void;
  hold(ctrl: boolean, alt: boolean): void;
  deselect(): void;
  copy(): void;
  paste(): void;
  selectAll(): void;
  selection(): Promise<TerminalExcerpt | null>;
  clear(): void;
  restart(): void;
  jumpToEnd(): void;
  find(query: string): void;
  findNext(older: boolean): void;
  stopFind(): void;
}

interface Shell {
  info: TerminalInfo;
  lines: string[];
  state: TerminalState;
}

const running: TerminalState = { status: "running", exitCode: null, signal: null, message: null };
const chats = new Map<string, Map<string, Shell>>();
const changed = signal(0);
const listeners = new Set<() => void>();

const chatOf = (server: string, thread: string) => {
  const key = `${server}/${thread}`;
  if (!chats.has(key)) chats.set(key, new Map());
  return chats.get(key)!;
};
const tell = () => {
  changed.update((n) => n + 1);
  for (const listener of [...listeners]) queueMicrotask(listener);
};
const prompt = "PS C:\\work\\harbor-api> ";

function open(server: string, thread: string, terminal: string): Shell {
  const chat = chatOf(server, thread);
  let shell = chat.get(terminal);
  if (!shell) {
    const number = /\d+/.exec(terminal)?.[0];
    chat.set(terminal, (shell = { info: { id: terminal, label: number ? `Terminal ${number}` : terminal, running: true, busy: false, exitCode: null }, lines: [], state: running }));
    queueMicrotask(tell);
  }
  return shell;
}

function enter(shell: Shell, line: string) {
  shell.lines.push(prompt + line);
  const [word, ...rest] = line.trim().split(/\s+/);
  if (word === "echo") shell.lines.push(rest.join(" "));
  else if (word === "clear") shell.lines = [];
  else if (word === "sleep") Object.assign(shell.info, { busy: true, label: line.trim() });
  else if (word === "exit") {
    const code = Number(rest[0] ?? 0);
    Object.assign(shell.info, { running: false, busy: false, exitCode: code });
    shell.state = { status: "exited", exitCode: code, signal: null, message: null };
  } else if (word) shell.lines.push(`${word}: not found`);
  tell();
}

export class TerminalList {
  constructor(
    private server: string,
    private thread: string,
  ) {}
  now(): TerminalListing | null {
    return { run: "1", terminals: [...chatOf(this.server, this.thread).values()].map((shell) => ({ ...shell.info })) };
  }
  onChange(listener: (listing: TerminalListing | null) => void) {
    const hear = () => listener(this.now());
    listeners.add(hear);
    return () => void listeners.delete(hear);
  }
  dispose() {}
}

export const Terminals = {
  close: async (server: string, thread: string, terminal: string) => {
    chatOf(server, thread).delete(terminal);
    tell();
  },
  run: async (server: string, thread: string, _project: string | null, terminal: string, command: TerminalCommand) => enter(open(server, thread, terminal), command.text),
};

export function TerminalView(props: {
  class?: string;
  ref?: (view: TerminalViewRef) => void;
  server: string;
  thread: string;
  project: string | null;
  terminal: string;
  fontFamily: string | null;
  fontSize: number;
  accessibilityLabel: string;
  onState?: (state: TerminalState) => void;
  onLink?: (link: TerminalLink) => void;
  onSelection?: (event: { selected: boolean }) => void;
  onHeld?: (held: TerminalHeld) => void;
  onFind?: (found: TerminalFind) => void;
  onFindRequest?: () => void;
  onFailure?: (event: { title: string; message: string }) => void;
}) {
  const shell = () => (changed(), open(props.server, props.thread, props.terminal));
  const focused = signal(false);
  let box: { focus(): void } | null = null;
  let query = "";
  let at = 0;
  const all = signal(false);
  const matches = () => untracked(shell).lines.filter((line) => query !== "" && line.toLowerCase().includes(query.toLowerCase())).length;
  effect(() => {
    const state = shell().state;
    queueMicrotask(() => props.onState?.(state));
  });
  const select = (on: boolean) => {
    all.set(on);
    props.onSelection?.({ selected: on });
  };
  untracked(() => props.ref)?.({
    focus: () => box?.focus(),
    typeText: () => props.onHeld?.({ ctrl: false, alt: false }),
    pressKey: () => props.onHeld?.({ ctrl: false, alt: false }),
    hold: () => {},
    deselect: () => select(false),
    copy: () => select(false),
    paste: () => {},
    selectAll: () => select(true),
    selection: async () => (untracked(all) ? { text: untracked(shell).lines.join("\n"), firstLine: 1, lastLine: untracked(shell).lines.length } : null),
    clear: () => {
      untracked(shell).lines = [];
      tell();
    },
    restart: () => {
      const now = untracked(shell);
      Object.assign(now, { lines: [], state: running });
      Object.assign(now.info, { running: true, busy: false, exitCode: null });
      tell();
    },
    jumpToEnd: () => {},
    find: (text) => {
      query = text;
      at = matches() > 0 ? 1 : 0;
      props.onFind?.({ current: at, count: matches() });
    },
    findNext: (older) => {
      const count = matches();
      at = count === 0 ? 0 : ((at - 1 + (older ? 1 : -1) + count) % count) + 1;
      props.onFind?.({ current: at, count });
    },
    stopFind: () => (query = ""),
  });
  // Headless tests type into fields only: this one stands for the keyboard of the terminal.
  const typed = signal("");
  const submit = () => {
    const now = untracked(shell);
    if (now.state.status === "running") enter(now, untracked(typed));
    typed.set("");
  };
  effect(() => (focused() ? keymap.bind("ctrl+shift+f", () => props.onFindRequest?.(), { overFocused: true }) : undefined));
  const font = () => ({ fontFamily: props.fontFamily ?? "Consolas", fontSize: props.fontSize });
  return (
    <View class={`p-2 ${props.class ?? ""}`} onFocusIn={() => focused.set(true)} onFocusOut={() => focused.set(false)}>
      {shell().lines.map((line) => (
        <Text class={all() ? "bg-terminal-selection text-foreground" : "text-foreground"} style={font()}>
          {line}
        </Text>
      ))}
      <View class="flex-row">
        <Text class="text-foreground" style={font()}>{shell().state.status === "running" ? prompt : ""}</Text>
        <Input class="min-w-0 flex-1 text-foreground" style={font()} ref={(input: { focus(): void }) => (box = input)} accessibilityLabel={props.accessibilityLabel} submitBehavior="submit" value={typed()} onChange={(event: { value: string }) => typed.set(event.value)} onSubmit={submit} />
      </View>
    </View>
  );
}
