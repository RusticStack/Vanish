// What an opened line of work shows.
import { cleanup, computed, effect, Scroll, Text, View, type JSX, type ScrollRef } from "nsh";
import { DiffView, TextView } from "nsh/base";
import { ChatOutput, type ChatCommand, type ChatDetail, type ChatEdit, type ChatField, type ChatOutputText, type ChatQuestions, type ChatRead, type ChatRun, type ChatSearch, type ChatTodo, type ChatTool, type ChatWeb } from "vanish-native";
import { fileMenu, openDiff, openFile } from "../../shell/files";
import { liveValue, setting, type ChatRef } from "../../shell/api";
import { Button, ContextMenu, cx, Icon, type IconName } from "../../ui";
import { Picture } from "./images";
import { openWeb } from "./links";
import { Markdown } from "./markdown";
import { CopyButton, Quiet, TextButton } from "./parts";
import { dataOf, once, type ChatView } from "./view";

const mono = "font-mono text-xs leading-[18px]";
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
    <If when={props.output.runs.some(styled)} else={<Text class={cx(mono, "text-muted-foreground")}>{props.output.plain}</Text>}>
      <Text class={cx(mono, "text-muted-foreground")}>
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

// Within this of its end, the output keeps following it.
const NEAR = 8;

function Output(props: { output: ChatOutputText; running: boolean }) {
  let box: ScrollRef | null = null;
  let follows = true;
  return (
    <If
      when={props.output.plain}
      else={
        props.running ? null : (
          <View class="border-t border-border px-3 py-1.5">
            <Quiet>No output.</Quiet>
          </View>
        )
      }
    >
      <View class="group border-t border-border">
        <Scroll
          ref={(node: ScrollRef) => (box = node)}
          class="max-h-80"
          contentClass="px-3 py-1.5"
          accessibilityLabel="Output"
          onScroll={(event) => (follows = event.contentSize.height - event.offset.y - event.size.height <= NEAR)}
        >
          <View
            onLayout={() => {
              if (follows && props.running) box?.scrollToEnd({ animated: false });
            }}
          >
            {props.output.cut ? <Quiet>Earlier output not shown</Quiet> : null}
            <Printed output={props.output} />
          </View>
        </Scroll>
        <View class="absolute right-2 top-1 select-none rounded-md bg-code opacity-0 group-hover:opacity-100 group-focus-within:opacity-100">
          <CopyButton label="Copy output" text={() => props.output.plain} />
        </View>
      </View>
    </If>
  );
}

const LINES = 4;

function Command(props: { view: ChatView; line: string; command: ChatCommand }) {
  const full = () => props.view.kept(`command:${props.line}`, false);
  const long = () => props.command.command.split("\n").length > LINES || props.command.command.length > 400;
  return (
    <View class="mt-1 overflow-hidden rounded-lg border border-border bg-code">
      <View class="group flex-row items-start gap-2 bg-foreground/5 px-3 py-1.5">
        <Text class={cx(mono, "select-none text-muted-foreground")}>$</Text>
        <View class="min-w-0 flex-1 items-start gap-1">
          <Text class={cx(mono, "text-foreground/85", long() && !full()() && "line-clamp-4")}>{props.command.command}</Text>
          {long() ? (
            <TextButton
              class="text-xs font-medium"
              label={full()() ? "Show less" : "Show more"}
              onPress={() => {
                props.view.hold();
                full().set(!full()());
              }}
            />
          ) : null}
        </View>
        {props.command.exitCode ? <Text class={cx(mono, "select-none text-destructive-foreground")}>{`exit ${props.command.exitCode}`}</Text> : null}
        <View class="-my-0.5 select-none flex-row opacity-0 group-hover:opacity-100 group-focus-within:opacity-100">
          <CopyButton label="Copy command" text={() => props.command.command} />
        </View>
      </View>
      <Each of={props.command.running && props.view.chat ? [props.command.item] : []} key={(item) => item}>
        {(item) => <Running chat={props.view.chat!} item={once(item)} before={props.command.output} />}
      </Each>
      {props.command.running && props.view.chat ? null : <Output output={props.command.output} running={props.command.running} />}
    </View>
  );
}

/** What a command prints now. The row itself only learns the end of it. */
function Running(props: { chat: ChatRef; item: string; before: ChatOutputText }) {
  const source = new ChatOutput(props.chat.server, props.chat.thread, props.item);
  cleanup(() => source.dispose());
  const live = liveValue({ now: () => source.now(), onChange: (listener) => source.onChange(listener) });
  return <Output output={live().started ? live().output : props.before} running />;
}

/** A file's name: opens the file, and has its menu. */
export function Path(props: { view: ChatView; path: string; line?: number | null; class?: string }) {
  const cut = () => Math.max(props.path.lastIndexOf("/"), props.path.lastIndexOf("\\")) + 1;
  const place = () => (props.line ? { line: props.line } : {});
  return (
    <ContextMenu
      items={fileMenu(props.view.chat, props.path, place())}
      trigger={
        <View
          role="link"
          class={cx("group min-w-0 shrink flex-row rounded-sm focus-visible:ring-2 focus-visible:ring-ring", props.class)}
          accessibilityLabel={`Open ${props.path}`}
          onPress={() => openFile(props.view.chat, props.path, place())}
        >
          <Text class={cx(mono, "min-w-0 shrink truncate text-muted-foreground")}>{props.path.slice(0, cut())}</Text>
          <Text class={cx(mono, "shrink-0 text-foreground/90 group-hover:underline")}>{props.path.slice(cut())}</Text>
        </View>
      }
    />
  );
}

const ROW = 20;
const MOST = 16;

function Edit(props: { view: ChatView; edit: ChatEdit }) {
  const changes = () => props.edit.files.length > 1 || props.edit.files.some((file) => file.from || file.operation !== "update");
  const count = new Intl.NumberFormat("en-US");
  return (
    <View class="mt-1 gap-2">
      {props.edit.files.length > 0 ? (
        <View class="gap-0.5">
          <Each of={props.edit.files} key={(file) => file.path}>
            {(file) => (
              <View class="flex-row items-center gap-1.5">
                {changes() ? <Text class={cx(mono, "shrink-0 text-muted-foreground")}>{file().operation}</Text> : null}
                {file().from ? <Text class={cx(mono, "min-w-0 shrink truncate text-muted-foreground")}>{`${file().from} →`}</Text> : null}
                <Path view={props.view} path={file().path} />
              </View>
            )}
          </Each>
        </View>
      ) : null}
      {props.edit.patch ? (
        <View class="overflow-hidden rounded-lg border border-border bg-code" style={{ height: Math.min(props.edit.rows, MOST) * ROW + 2 }}>
          <DiffView
            patch={props.edit.patch}
            layout="unified"
            lineHeight={ROW}
            fontSize={12}
            softWrap={setting("wordWrap")}
            class="flex-1"
          />
        </View>
      ) : null}
      {props.edit.failure ? (
        <Box>
          <Text class={cx(mono, "text-muted-foreground")}>{props.edit.failure}</Text>
        </Box>
      ) : null}
      <View class="select-none flex-row items-center gap-2">
        {props.edit.additions != null || props.edit.deletions != null ? (
          <View class="flex-row gap-1.5" accessible accessibilityLabel={`${count.format(props.edit.additions ?? 0)} additions, ${count.format(props.edit.deletions ?? 0)} deletions`}>
            <Text class={cx(mono, "text-success-foreground")}>{`+${count.format(props.edit.additions ?? 0)}`}</Text>
            <Text class={cx(mono, "text-destructive-foreground")}>{`-${count.format(props.edit.deletions ?? 0)}`}</Text>
          </View>
        ) : null}
        <Button variant="outline" size="xs" label="Open diff" onPress={() => openDiff(props.view.chat, { scope: { kind: "tool-call", item: props.edit.item }, path: props.edit.files[0]?.path })} />
        {props.edit.cut ? <Text class="text-xs text-muted-foreground">The diff is longer than shown here.</Text> : null}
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
        {range() ? <Text class={cx(mono, "select-none text-muted-foreground tabular-nums")}>{range()!}</Text> : null}
      </View>
      <Box label="File contents" class="max-h-64" contentClass="flex-row gap-3 px-2.5 py-1.5">
        {numbers() ? <Text class={cx(mono, "select-none text-right text-muted-foreground/80 tabular-nums")}>{numbers()!}</Text> : null}
        <Code class="min-w-0 flex-1" code={props.read.code} language={languageOf(props.read.path)} />
      </Box>
      {props.read.note ? <Text class="border-t border-border px-2.5 py-1.5 text-xs text-muted-foreground">{props.read.note}</Text> : null}
    </View>
  );
}

function Search(props: { view: ChatView; search: ChatSearch }) {
  return (
    <View class={cx("mt-1", frame)}>
      {props.search.pattern ? <Text class={cx(mono, "border-b border-border px-2.5 py-1.5 text-foreground/85")}>{props.search.pattern}</Text> : null}
      <Box class="max-h-96" label="Search results">
        <Each of={props.search.files} key={(file) => file.path}>
          {(file) => (
            <View class="gap-0.5 border-b border-border px-2.5 py-1.5 last:border-b-0">
              <View class="flex-row items-center gap-2">
                <Path view={props.view} path={file().path} />
                {file().lines.length > 1 ? <Text class={cx(mono, "select-none text-muted-foreground/60")}>{`${file().lines.length} matches`}</Text> : null}
              </View>
              <Each of={file().lines} key={(_, at) => at}>
                {(line) => (
                  <View class="flex-row gap-3">
                    {line().line != null ? <Text class={cx(mono, "w-9 shrink-0 select-none text-right text-muted-foreground/60 tabular-nums")}>{String(line().line)}</Text> : null}
                    <Text class={cx(mono, "line-clamp-3 min-w-0 flex-1 text-muted-foreground")}>{line().text}</Text>
                  </View>
                )}
              </Each>
            </View>
          )}
        </Each>
        {props.search.more > 0 ? <Text class="px-2.5 py-1.5 text-xs text-muted-foreground">{`${props.search.more} more`}</Text> : null}
        {props.search.files.length === 0 ? <Text class="px-2.5 py-1.5 text-xs italic text-muted-foreground">No results.</Text> : null}
      </Box>
    </View>
  );
}

function Web(props: { web: ChatWeb }) {
  return (
    <View class="mt-1 gap-1.5">
      <Each of={props.web.queries} key={(query) => query}>
        {(query) => <Text class={cx(mono, "text-foreground/85")}>{query()}</Text>}
      </Each>
      <Each of={props.web.results} key={(_, at) => at}>
        {(result) => (
          <View class="gap-0.5">
            {result().url ? (
              <View class="group flex-row items-center gap-1 self-start rounded-sm focus-visible:ring-2 focus-visible:ring-ring" role="link" accessibilityLabel={result().title} onPress={() => void openWeb(result().url!)}>
                <Text class="min-w-0 shrink truncate text-xs font-medium text-foreground group-hover:underline">{result().title}</Text>
                <Icon name="external-link" size="xs" />
              </View>
            ) : (
              <Text class="text-xs font-medium text-foreground">{result().title}</Text>
            )}
            {result().snippet ? <Text class="text-xs text-muted-foreground">{result().snippet}</Text> : null}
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
    <Text class={mono}>
      <Text class="text-muted-foreground">{`${props.field.name} `}</Text>
      <Text class="text-foreground/85">{props.field.value}</Text>
    </Text>
  );
}

function Tool(props: { view: ChatView; tool: ChatTool }) {
  return (
    <View class="mt-1 gap-1.5">
      {props.tool.image ? <Picture view={props.view} src={props.tool.image} name="Tool output image" class="max-h-64" /> : null}
      <Each of={props.tool.input} key={(field) => field.name}>
        {(field) => <Field field={field()} />}
      </Each>
      {props.tool.output ? (
        <View class="group">
          <Box label="Output" class="max-h-80 rounded-lg border border-border bg-code" contentClass="px-3 py-1.5">
            {props.tool.json ? <Code code={props.tool.output} language="json" /> : <Text class={cx(mono, "text-muted-foreground")}>{props.tool.output}</Text>}
            {props.tool.cut ? <Quiet>The output is longer than shown here.</Quiet> : null}
          </Box>
          <View class="absolute right-2 top-1 select-none rounded-md bg-code opacity-0 group-hover:opacity-100 group-focus-within:opacity-100">
            <CopyButton label="Copy output" text={() => props.tool.output} />
          </View>
        </View>
      ) : null}
    </View>
  );
}

function Questions(props: { asked: ChatQuestions }) {
  return (
    <View class="mt-1 gap-2">
      <Each of={props.asked.questions} key={(_, at) => at}>
        {(asked) => (
          <View class="gap-1">
            <Text class="text-sm text-muted-foreground">{asked().question}</Text>
            <Text class="pl-3 text-sm text-foreground/80">{asked().answer ?? asked().options.map((option) => `• ${option}`).join("\n")}</Text>
          </View>
        )}
      </Each>
    </View>
  );
}

/** Asks for what the server left out. */
function Loading(props: { view: ChatView; line: string }) {
  effect(() => void props.view.feed.fetch(props.line));
  return <Quiet>Loading output…</Quiet>;
}

export function Detail(props: { view: ChatView; line: string; detail: ChatDetail }) {
  const kind = computed(() => props.detail.kind);
  const data = <K extends ChatDetail["kind"]>(name: K) => dataOf(() => props.detail, name);
  const body = (): JSX.Element => {
    const now = kind();
    switch (now) {
      case "loading":
        return <Loading view={props.view} line={props.line} />;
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
        return <Web web={web()} />;
      }
      case "todo": {
        const todo = data(now);
        return <Todo todo={todo()} />;
      }
      case "tool": {
        const tool = data(now);
        return <Tool view={props.view} tool={tool()} />;
      }
      case "question": {
        const asked = data(now);
        return <Questions asked={asked()} />;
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
