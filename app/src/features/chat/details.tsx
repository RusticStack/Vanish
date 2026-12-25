// What an opened line of work shows.
import { cleanup, computed, effect, Scroll, signal, Text, View, type JSX } from "nsh";
import { DiffView, TextView } from "nsh/base";
import { ChatOutput, type ChatCommand, type ChatDetail, type ChatEdit, type ChatField, type ChatMissing, type ChatOutputText, type ChatQuestions, type ChatRead, type ChatRun, type ChatSearch, type ChatTodo, type ChatTool, type ChatWeb } from "vanish-native";
import { fileMenu, openDiff, openFile } from "../../shell/files";
import { codeFont, setting } from "../../shell/api";
import { instanceState } from "../../shell/instance";
import { Button, ContextMenu, cx, Icon, type IconName } from "../../ui";
import type { Asset } from "./assets";
import { AnswerFiles } from "./attachments";
import { Picture } from "./images";
import { Grip } from "./grip";
import { openWeb } from "./web";
import { Markdown } from "./markdown";
import { CopyButton, Follow, Quiet, TextButton } from "./parts";
import { dataOf, once, type ChatView } from "./view";

const mono = "font-mono";
/** As large as the setting for code says. */
const size = () => {
  const { fontSize } = codeFont();
  return { fontSize, lineHeight: Math.round(fontSize * 1.5) };
};
const frame = "overflow-hidden rounded-md border border-border bg-muted";

/** Text that scrolls in its own box once it is high. */
function Box(props: { children: JSX.Element; label?: string; class?: string; contentClass?: string }) {
  return (
    <Scroll class={props.class ?? "max-h-80"} contentClass={props.contentClass} accessibilityLabel={props.label}>
      {props.children}
    </Scroll>
  );
}

const styled = (run: ChatRun) => run.color || run.background || run.bold || run.dim || run.italic || run.underline || run.strike;

/** Output of a program, in the colors it asked for. */
function Printed(props: { output: ChatOutputText }) {
  return (
    <If when={props.output.runs.some(styled)} else={<Text style={size()} class={cx(mono, "text-muted-foreground")}>{props.output.plain}</Text>}>
      <Text style={size()} class={cx(mono, "text-muted-foreground")}>
        {props.output.runs.map((run) => (
          <Text
            style={{
              color: run.color ?? undefined,
              backgroundColor: run.background ?? undefined,
              fontWeight: run.bold ? "700" : undefined,
              fontStyle: run.italic ? "italic" : undefined,
              opacity: run.dim ? 0.6 : undefined,
              textDecorationLine: run.underline ? "underline" : run.strike ? "line-through" : undefined,
            }}
          >
            {run.text}
          </Text>
        ))}
      </Text>
    </If>
  );
}

function Output(props: { view: ChatView; line: string; output: ChatOutputText; running: boolean }) {
  const chosen = () => props.view.kept<number | null>(`height:${props.line}`, null);
  const shown = signal(0);
  const resize = (height: number | null) => {
    props.view.hold();
    chosen().set(height);
  };
  return (
    <If
      when={props.output.plain}
      else={
        <If when={!props.running}>
          <View class="border-t border-border px-3 py-1.5">
            <Quiet>No output.</Quiet>
          </View>
        </If>
      }
    >
      <View class="group border-t border-border">
        <Follow live={props.running} class={chosen()() === null ? "max-h-80" : undefined} height={chosen()()} contentClass="px-3 py-1.5" label="Output" onHeight={shown.set}>
          <If when={props.output.cut}><Quiet>Earlier output not shown</Quiet></If>
          <Printed output={props.output} />
        </Follow>
        <View class="absolute right-2 top-1 select-none rounded-md bg-code opacity-0 group-hover:opacity-100 group-focus-within:opacity-100">
          <CopyButton label="Copy output" text={() => props.output.plain} />
        </View>
        <Grip label="Resize command output" height={shown} onResize={resize} />
      </View>
    </If>
  );
}

/** Asks for what the server left out, again when the line changed meanwhile. */
function Loading(props: { view: ChatView; line: string; detail: object }) {
  effect(() => {
    if (props.detail) void props.view.feed.fetch(props.line);
  });
  return <Quiet>Loading output…</Quiet>;
}

/** What stands where the output comes: it is asked for, or it does not come. */
const Absent = (props: { view: ChatView; line: string; detail: { loading: boolean; missing?: ChatMissing | null }; class?: string }) => (
  <If when={props.detail.loading || props.detail.missing}>
    <View class={props.class}>
      <If when={props.detail.missing} else={<Loading view={props.view} line={props.line} detail={props.detail} />}>
        {(missing) => <Quiet failed={missing().failed}>{missing().message}</Quiet>}
      </If>
    </View>
  </If>
);

const LINES = 4;
/** A cmdlet or a variable that gets a value. */
const powershell = /(^|[|;(]\s*)([A-Z][a-z]+-[A-Z]\w+|\$\w+\s*=)/m;

export function Command(props: { view: ChatView; line: string; command: ChatCommand }) {
  const full = () => props.view.kept(`command:${props.line}`, false);
  const follows = () => props.command.running && props.command.item !== "";
  const long = () => props.command.command.split("\n").length > LINES || props.command.command.length > 400;
  return (
    <View class="mt-1 overflow-hidden rounded-lg border border-border bg-code">
      <View class="group flex-row items-start gap-2 bg-foreground/5 px-3 py-1.5">
        <Text style={size()} class={cx(mono, "select-none text-muted-foreground")}>$</Text>
        <View class="min-w-0 flex-1 items-start gap-1">
          <View class="w-full overflow-hidden" style={{ maxHeight: long() && !full()() ? LINES * size().lineHeight : undefined }}>
            <Code class="w-full shrink-0" code={props.command.command} language={powershell.test(props.command.command) ? "powershell" : "bash"} />
          </View>
          <If when={long()}>
            <TextButton
              class="text-xs font-medium"
              label={full()() ? "Show less" : "Show more"}
              onPress={() => {
                props.view.hold();
                full().set(!full()());
              }}
            />
          </If>
        </View>
        <If when={props.command.exitCode}>{(exitCode) => <Text style={size()} class={cx(mono, "select-none text-destructive-foreground")}>{`exit ${exitCode()}`}</Text>}</If>
        <View class="-my-0.5 select-none flex-row opacity-0 group-hover:opacity-100 group-focus-within:opacity-100">
          <CopyButton label="Copy command" text={() => props.command.command} />
        </View>
      </View>
      <Each of={follows() ? [props.command.item] : []} key={(item) => item}>
        {(item) => <Running view={props.view} line={props.line} server={props.view.chat.server} thread={props.command.thread ?? props.view.chat.thread} item={once(item)} before={props.command.output} />}
      </Each>
      <If when={!follows()}><Absent view={props.view} line={props.line} detail={props.command} class="border-t border-border px-3 py-1.5" /></If>
      <If when={!follows() && !props.command.loading && !props.command.missing}><Output view={props.view} line={props.line} output={props.command.output} running={props.command.running} /></If>
    </View>
  );
}

/** What a command prints now. The row itself only learns the end of it. */
function Running(props: { view: ChatView; line: string; server: string; thread: string; item: string; before: ChatOutputText }) {
  const source = new ChatOutput(props.server, props.thread, props.item);
  const { state: live, end } = instanceState(source, () => source.now());
  cleanup(end);
  return (
    <If when={live().started || !live().error} else={<View class="border-t border-border px-3 py-1.5"><Quiet failed>{`Couldn't load output: ${live().error}`}</Quiet></View>}>
      <Output view={props.view} line={props.line} output={live().started ? live().output : props.before} running />
    </If>
  );
}

/** A file's name: opens the file, and has its menu. */
function Path(props: { view: ChatView; path: string; line?: number | null }) {
  const cut = () => Math.max(props.path.lastIndexOf("/"), props.path.lastIndexOf("\\")) + 1;
  const place = () => (props.line ? { line: props.line } : {});
  return (
    <ContextMenu
      items={fileMenu(props.view.chat, props.path, place())}
      trigger={
        <View
          role="link"
          class="group min-w-0 shrink flex-row rounded-sm focus-visible:ring-2 focus-visible:ring-ring"
          accessibilityLabel={`Open ${props.path}`}
          onPress={() => openFile(props.view.chat, props.path, place())}
        >
          <Text style={size()} class={cx(mono, "min-w-0 shrink truncate text-muted-foreground")}>{props.path.slice(0, cut())}</Text>
          <Text style={size()} class={cx(mono, "shrink-0 text-foreground/90 group-hover:underline")}>{props.path.slice(cut())}</Text>
        </View>
      }
    />
  );
}

const rowHeight = () => Math.round(codeFont().fontSize * 1.55);
const MOST = 16;

/** What a change of a file is called when nothing else happened to it: Codex says one, the others the other. */
const plain = new Set(["edit", "update"]);

function Edit(props: { view: ChatView; edit: ChatEdit }) {
  const changes = () => props.edit.files.length > 1 || props.edit.files.some((file) => file.from || !plain.has(file.operation));
  const count = new Intl.NumberFormat("en-US");
  return (
    <View class="mt-1 gap-2">
      <If when={props.edit.files.length > 0}>
        <View class="gap-0.5">
          <Each of={props.edit.files} key={(file) => file.path}>
            {(file) => (
              <View class="flex-row items-center gap-1.5">
                <If when={changes()}><Text style={size()} class={cx(mono, "shrink-0 text-muted-foreground")}>{file().operation}</Text></If>
                <If when={file().from}>{(from) => <Text style={size()} class={cx(mono, "min-w-0 shrink truncate text-muted-foreground")}>{`${from()} →`}</Text>}</If>
                <Path view={props.view} path={file().path} />
              </View>
            )}
          </Each>
        </View>
      </If>
      <If when={props.edit.patch}>
        {(patch) => (
          <View class="overflow-hidden rounded-lg border border-border bg-code" style={{ height: Math.min(props.edit.rows, MOST) * rowHeight() + 2 }}>
            <DiffView
              patch={patch()}
              layout="unified"
              lineHeight={rowHeight()}
              fontSize={codeFont().fontSize}
              softWrap={setting("wordWrap")}
              class="flex-1"
            />
          </View>
        )}
      </If>
      <If when={props.edit.failure}>
        {(failure) => (
          <Box>
            <Text style={size()} class={cx(mono, "text-muted-foreground")}>{failure()}</Text>
          </Box>
        )}
      </If>
      <View class="select-none flex-row items-center gap-2">
        <If when={props.edit.additions != null || props.edit.deletions != null}>
          <View class="flex-row gap-1.5" accessible accessibilityLabel={`${count.format(props.edit.additions ?? 0)} additions, ${count.format(props.edit.deletions ?? 0)} deletions`}>
            <Text style={size()} class={cx(mono, "text-success-foreground")}>{`+${count.format(props.edit.additions ?? 0)}`}</Text>
            <Text style={size()} class={cx(mono, "text-destructive-foreground")}>{`-${count.format(props.edit.deletions ?? 0)}`}</Text>
          </View>
        </If>
        <Button variant="outline" size="xs" label="Open diff" onPress={() => openDiff(props.view.chat, { scope: { kind: "tool-call", item: props.edit.item }, path: props.edit.files[0]?.path })} />
        <If when={props.edit.cut}><Text class="text-xs text-muted-foreground">The diff is longer than shown here.</Text></If>
      </View>
    </View>
  );
}

const languageOf = (path: string) => /\.([a-z0-9]+)$/i.exec(path)?.[1]?.toLowerCase();

function Code(props: { code: string; language?: string; class?: string }) {
  const fence = () => {
    const longest = Math.max(2, ...(props.code.match(/`+/g) ?? []).map((run) => run.length));
    return "`".repeat(longest + 1);
  };
  return (
    <TextView
      markdown={`${fence()}${props.language ?? ""}\n${props.code}\n${fence()}`}
      codeBlockLanguageLabel={false}
      codeBlockActions={[]}
      class={props.class}
      classes={{ codeBlock: "rounded-none border-0 bg-transparent", codeBlockCode: cx("p-0", mono) }}
      styles={{ codeBlockCode: size() }}
    />
  );
}

function Read(props: { view: ChatView; read: ChatRead }) {
  const range = () => (props.read.from == null ? null : props.read.to != null && props.read.to !== props.read.from ? `L${props.read.from}-${props.read.to}` : `L${props.read.from}`);
  const numbers = () => {
    const from = props.read.from;
    return from == null ? null : props.read.code.split("\n").map((_, at) => from + at).join("\n");
  };
  return (
    <View class={cx("mt-1", frame)}>
      <View class="flex-row items-center gap-2 border-b border-border px-2.5 py-1.5">
        <Path view={props.view} path={props.read.path} line={props.read.from} />
        <View class="flex-1" />
        <If when={range()}>{(range) => <Text style={size()} class={cx(mono, "select-none text-muted-foreground tabular-nums")}>{range()}</Text>}</If>
      </View>
      <Box label="File contents" class="max-h-64" contentClass="flex-row gap-3 px-2.5 py-1.5">
        <If when={numbers()}>{(numbers) => <Text style={size()} class={cx(mono, "select-none text-right text-muted-foreground/80 tabular-nums")}>{numbers()}</Text>}</If>
        <Code class="min-w-0 flex-1" code={props.read.code} language={languageOf(props.read.path)} />
      </Box>
      <If when={props.read.note}>{(note) => <Text class="border-t border-border px-2.5 py-1.5 text-xs text-muted-foreground">{note()}</Text>}</If>
    </View>
  );
}

/** More marks than this in a line say nothing. */
const MARKS = 20;
const LONGEST = 1000;

/** What a search looks for, unless its pattern is one that could take long. */
function finder(pattern: string | null | undefined): RegExp | null {
  if (!pattern) return null;
  const slow = (pattern.match(/[*+?{]/g)?.length ?? 0) > 1 || (pattern.match(/\|/g)?.length ?? 0) > 3 || /\)[*+?{]/.test(pattern);
  if (slow) return null;
  try {
    return new RegExp(pattern, "g");
  } catch {
    return new RegExp(pattern.replace(/[.*+?^${}()|[\]\\]/g, (sign) => `\\${sign}`), "g");
  }
}

/** A line cut where the pattern begins and ends; every second piece is a match. */
function pieces(line: string, find: RegExp | null): string[] {
  if (!find || line.length > LONGEST) return [line];
  const cut = (find: RegExp) => {
    const parts: string[] = [];
    let from = 0;
    for (const match of line.matchAll(find)) {
      if (!match[0] || parts.length >= 2 * MARKS) break;
      parts.push(line.slice(from, match.index), match[0]);
      from = match.index + match[0].length;
    }
    return [...parts, line.slice(from)];
  };
  const exact = cut(find);
  return exact.length > 1 ? exact : cut(new RegExp(find.source, "gi"));
}

function Search(props: { view: ChatView; search: ChatSearch }) {
  const find = computed(() => finder(props.search.looked));
  return (
    <View class={cx("mt-1", frame)}>
      <If when={props.search.pattern}>{(pattern) => <Text style={size()} class={cx(mono, "border-b border-border px-2.5 py-1.5 text-foreground/85")}>{pattern()}</Text>}</If>
      <Box class="max-h-96" label="Search results">
        <Each of={props.search.files} key={(file) => file.path}>
          {(file) => (
            <View class="gap-0.5 border-b border-border px-2.5 py-1.5 last:border-b-0">
              <View class="flex-row items-center gap-2">
                <Path view={props.view} path={file().path} />
                <If when={file().lines.length > 1}><Text style={size()} class={cx(mono, "select-none text-muted-foreground/60")}>{`${file().lines.length} matches`}</Text></If>
              </View>
              <Each of={file().lines} key={(_, at) => at}>
                {(line) => (
                  <View class="flex-row gap-3">
                    <If when={line().line != null}><Text style={size()} class={cx(mono, "w-9 shrink-0 select-none text-right text-muted-foreground/60 tabular-nums")}>{String(line().line)}</Text></If>
                    <Text style={size()} class={cx(mono, "line-clamp-3 min-w-0 flex-1 text-muted-foreground")}>
                      {pieces(line().text, find()).map((piece, at) => (at % 2 === 0 ? piece : <Text class="bg-warning/20 text-foreground">{piece}</Text>))}
                    </Text>
                  </View>
                )}
              </Each>
            </View>
          )}
        </Each>
        <If when={props.search.more > 0}><Text class="px-2.5 py-1.5 text-xs text-muted-foreground">{`${props.search.more} more`}</Text></If>
        <If when={props.search.failure}>{(failure) => <Text style={size()} class={cx(mono, "px-2.5 py-1.5 text-destructive-foreground")}>{failure()}</Text>}</If>
        <If when={props.search.files.length === 0 && !props.search.failure}><Text class="px-2.5 py-1.5 text-xs italic text-muted-foreground">No results.</Text></If>
      </Box>
    </View>
  );
}

function Web(props: { view: ChatView; web: ChatWeb }) {
  return (
    <View class="mt-1 gap-1.5">
      <Each of={props.web.queries} key={(query) => query}>
        {(query) => <Text style={size()} class={cx(mono, "text-foreground/85")}>{query()}</Text>}
      </Each>
      <Each of={props.web.results} key={(_, at) => at}>
        {(result) => (
          <View class="gap-0.5">
            <If when={result().url} else={<Text class="text-xs font-medium text-foreground">{result().title}</Text>}>
              {(url) => (
                <View class="group flex-row items-center gap-1 self-start rounded-sm focus-visible:ring-2 focus-visible:ring-ring" role="link" accessibilityLabel={result().title} onPress={() => void openWeb(props.view, url())}>
                  <Text class="min-w-0 shrink truncate text-xs font-medium text-foreground group-hover:underline">{result().title}</Text>
                  <Icon name="external-link" size="xs" />
                </View>
              )}
            </If>
            <If when={result().snippet}>{(snippet) => <Text class="text-xs text-muted-foreground">{snippet()}</Text>}</If>
          </View>
        )}
      </Each>
    </View>
  );
}

const steps: Record<ChatTodo["steps"][number]["state"], { icon: IconName; tint: string; text: string }> = {
  done: { icon: "check", tint: "tint-success", text: "text-muted-foreground" },
  running: { icon: "circle-dot", tint: "tint-info", text: "text-foreground" },
  open: { icon: "circle", tint: "tint-muted-foreground", text: "text-muted-foreground" },
};

function Todo(props: { todo: ChatTodo }) {
  return (
    <View class="mt-1 gap-1" role="list">
      <Each of={props.todo.steps} key={(_, at) => at}>
        {(step) => (
          <View class="flex-row items-start gap-2" accessible accessibilityLabel={`${step().text}, ${step().state}`}>
            <View class="h-5 justify-center">
              <Icon name={steps[step().state].icon} size="sm" class={steps[step().state].tint} />
            </View>
            <Text class={cx("min-w-0 flex-1 text-sm", steps[step().state].text)}>{step().text}</Text>
          </View>
        )}
      </Each>
    </View>
  );
}

function Field(props: { field: ChatField }) {
  return (
    <If
      when={props.field.json}
      else={
        <Text style={size()} class={mono}>
          <Text class="text-muted-foreground">{`${props.field.name} `}</Text>
          <Text class="text-foreground/85">{props.field.value}</Text>
        </Text>
      }
    >
      <View class="gap-0.5">
        <If when={props.field.name}>{(name) => <Text style={size()} class={cx(mono, "text-muted-foreground")}>{name()}</Text>}</If>
        <Box label={props.field.name || "Arguments"}><Code code={props.field.value} language="json" /></Box>
      </View>
    </If>
  );
}

function Tool(props: { view: ChatView; line: string; tool: ChatTool }) {
  const pictures = computed((): Asset[] => {
    const { image, images, item } = props.tool;
    const name = "Tool output image";
    if (image) return [{ kind: "file", at: image, name }];
    return Array.from({ length: images }, (_, index) => ({ kind: "output", at: item, index, name }));
  });
  return (
    <View class="mt-1 gap-1.5">
      <Each of={pictures()} key={(asset) => `${asset.kind} ${asset.at} ${asset.index}`}>
        {(asset) => <Picture view={props.view} asset={asset()} beside={pictures()} most={{ height: 256 }} />}
      </Each>
      <Each of={props.tool.input} key={(field) => field.name}>
        {(field) => <Field field={field()} />}
      </Each>
      <Absent view={props.view} line={props.line} detail={props.tool} />
      <If when={props.tool.loading || props.tool.missing ? null : props.tool.output}>
        {(output) => (
          <View class="group">
            <Box label="Output" class="max-h-80 rounded-lg border border-border bg-code" contentClass="px-3 py-1.5">
              <If when={props.tool.json} else={<Text style={size()} class={cx(mono, "text-muted-foreground")}>{output()}</Text>}><Code code={output()} language="json" /></If>
              <If when={props.tool.cut}><Quiet>The output is longer than shown here.</Quiet></If>
            </Box>
            <View class="absolute right-2 top-1 select-none rounded-md bg-code opacity-0 group-hover:opacity-100 group-focus-within:opacity-100">
              <CopyButton label="Copy output" text={() => output()} />
            </View>
          </View>
        )}
      </If>
    </View>
  );
}

function Questions(props: { view: ChatView; asked: ChatQuestions }) {
  return (
    <View class="mt-1 gap-2">
      <Each of={props.asked.questions} key={(_, at) => at}>
        {(asked) => (
          <View class="gap-1">
            <Text class="text-sm text-muted-foreground">{asked().question}</Text>
            <Text class="pl-3 text-sm text-foreground/80">{asked().answer ?? asked().options.map((option) => `• ${option}`).join("\n")}</Text>
            <If when={asked().files.length > 0}><AnswerFiles view={props.view} files={asked().files} /></If>
          </View>
        )}
      </Each>
    </View>
  );
}

export function Detail(props: { view: ChatView; line: string; detail: ChatDetail }) {
  const kind = computed(() => props.detail.kind);
  const data = <K extends ChatDetail["kind"]>(name: K) => dataOf(() => props.detail, name);
  const body = (): JSX.Element => {
    const now = kind();
    switch (now) {
      case "loading":
        return <Loading view={props.view} line={props.line} detail={props.detail} />;
      case "missing": {
        const missing = data(now);
        return <Quiet failed={missing().failed}>{missing().message}</Quiet>;
      }
      case "command": {
        const command = data(now);
        return <Command view={props.view} line={props.line} command={command()} />;
      }
      case "edit": {
        const edit = data(now);
        return <Edit view={props.view} edit={edit()} />;
      }
      case "read": {
        const read = data(now);
        return <Read view={props.view} read={read()} />;
      }
      case "search": {
        const search = data(now);
        return <Search view={props.view} search={search()} />;
      }
      case "web": {
        const web = data(now);
        return <Web view={props.view} web={web()} />;
      }
      case "todo": {
        const todo = data(now);
        return <Todo todo={todo()} />;
      }
      case "tool": {
        const tool = data(now);
        return <Tool view={props.view} line={props.line} tool={tool()} />;
      }
      case "question": {
        const asked = data(now);
        return <Questions view={props.view} asked={asked()} />;
      }
      case "thought": {
        const thought = data(now);
        return <Markdown view={props.view} text={thought().text} voice="thought" />;
      }
      case "text": {
        const text = data(now);
        return <Text class="text-sm text-muted-foreground">{text().text}</Text>;
      }
    }
  };
  return <View class="mb-1.5 ml-7 min-w-0 pr-1">{body()}</View>;
}
