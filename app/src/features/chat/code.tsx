// Code in messages: its buttons, a Markdown file shown as one, and diagrams.
import { effect, Image, signal, Text, View, type JSX } from "nsh";
import { TextView, type TextViewCodeBlock } from "nsh/base";
import { Files } from "vanish-native";
import { codeFont } from "../../shell/appearance";
import { attempt, findProject, findThread, setting } from "../../shell/api";
import { runInTerminal } from "../../shell/terminals";
import { Button, fileIcon, Icon, LanguageIcon, languageMark, tooltip } from "../../ui";
import { markedCode } from "./found";
import { show } from "./images";
import { CopyButton, Quiet } from "./parts";
import { once, type ChatView } from "./view";

export interface CodeProps {
  view: ChatView;
  block: TextViewCodeBlock;
  /** The message it is part of. */
  text: string;
  item?: string;
  /** An answer, whose Markdown and commands are for the user. */
  answer: boolean;
  /** The text still arrives. */
  streaming: boolean;
  /** What find looks for in this message, and where in this code the match is that it is on. */
  found: string | null;
  at: number | null;
  /** Shows the code of a Markdown file as what it says. */
  rendered: (markdown: string) => JSX.Element;
}

const shell = /^(sh|bash|zsh|fish|shell|powershell|pwsh)$/i;
const markdown = /^(md|markdown)$/i;

/** The file a block says it is: `title="main.rs"`, or a word that looks like one. */
function titleOf(meta: string | undefined): string | null {
  const named = /(?:^|\s)(?:title|file|filename)=(?:"([^"]+)"|'([^']+)'|(\S+))/.exec(meta ?? "");
  if (named) return named[1] ?? named[2] ?? named[3]!;
  return meta?.split(/\s+/).find((word) => /^[^=:{}"']*[^=:{}"'./\\]\.[a-z]\w{0,9}$/i.test(word)) ?? null;
}

/** What the user chose for a block: long lines, and its other side. */
interface Choice {
  wrap?: boolean;
  other?: boolean;
}

const frontmatter = /^---\n[\s\S]*?\n---\n/;

/** The language of a block: its mark, or its name where it has none. */
function Language(props: { name: string }) {
  return (
    <View class="min-w-0 flex-1 flex-row items-center">
      <If when={languageMark(props.name)} else={<Text class="min-w-0 truncate font-mono text-2xs text-muted-foreground">{props.name}</Text>}>
        {(mark) => <View tooltip={tooltip(props.name)}><LanguageIcon mark={mark()} name={props.name} /></View>}
      </If>
    </View>
  );
}

export function Code(props: CodeProps) {
  // A block is made again with every piece of it that arrives, so what was chosen for it is kept outside.
  const choices = props.view.kept<Readonly<Record<string, Choice>>>("code", {});
  const id = () => [props.item ?? "", props.block.language ?? "", props.block.code.split("\n", 1)[0]].join(" ");
  const choice = (): Choice => choices()[id()] ?? {};
  const choose = (next: Choice) => {
    props.view.hold();
    choices.set({ ...once(choices), [once(id)]: { ...once(choice), ...next } });
  };
  // The code of an open fence is the last of the text.
  const closed = () => !props.streaming && !props.text.trimEnd().endsWith(props.block.code.trimEnd());
  const wrap = () => choice().wrap ?? setting("wordWrap");
  const title = () => titleOf(props.block.meta);
  const file = () => props.answer && closed() && markdown.test(props.block.language ?? "");
  const command = () => {
    const chat = props.view.chat;
    const one = props.block.code.trim() !== "" && !/[\p{Cc}]|\\$/u.test(props.block.code);
    if (!chat || !props.answer || !one || !closed() || !shell.test(props.block.language ?? "")) return false;
    return findProject(chat.server, findThread(chat)?.projectId) !== undefined;
  };
  const size = () => codeFont().fontSize;
  return (
    <If when={!(closed() && props.block.language === "mermaid" && props.block.code.trim() !== "")} else={<Diagram {...props} source={choice().other ?? false} onTurn={() => choose({ other: !choice().other })} />}>
      <View class="w-full overflow-hidden rounded-lg bg-input/32">
        <View class="min-h-8 select-none flex-row items-center gap-0.5 pl-3 pr-1.5 pt-1" role="toolbar" accessibilityLabel="Code block actions">
          <If when={title()} else={<Language name={props.block.language ?? "text"} />}>
            {(title) => (
              <View class="min-w-0 flex-1 flex-row items-center gap-1.5" tooltip={tooltip(title())}>
                <If when={languageMark(title())} else={<Icon name={fileIcon(title())} size="sm" />}>{(mark) => <LanguageIcon mark={mark()} />}</If>
                <Text class="min-w-0 shrink truncate font-mono text-2xs text-muted-foreground">{title().split(/[\\/]/).at(-1)}</Text>
              </View>
            )}
          </If>
          <If when={!(file() && choice().other)}>
            <Button
              variant="ghost-muted"
              size="icon-xs"
              icon="wrap-text"
              selected={wrap()}
              accessibilityLabel={wrap() ? "Disable line wrap" : "Wrap lines"}
              hint={wrap() ? "Disable line wrap" : "Wrap lines"}
              onPress={() => choose({ wrap: !wrap() })}
            />
          </If>
          <If when={command()}>
            <Button
              variant="ghost-muted"
              size="icon-xs"
              icon="play"
              accessibilityLabel="Run in terminal"
              hint="Run in terminal"
              onPress={() => void attempt("Unable to run the command", runInTerminal(props.view.chat, props.block.code.trim()))}
            />
          </If>
          <If when={file()}>
            <Button
              variant="ghost-muted"
              size="icon-xs"
              icon={choice().other ? "code-xml" : "eye"}
              accessibilityLabel={choice().other ? "Show markdown source" : "Show rendered markdown"}
              hint={choice().other ? "Show markdown source" : "Show rendered markdown"}
              onPress={() => choose({ other: !choice().other })}
            />
          </If>
          <CopyButton text={() => props.block.code} label="Copy code" />
        </View>
        <If
          when={!(file() && choice().other)}
          else={<View class="mt-1 border-t border-border bg-background p-3">{props.rendered(props.block.code.replace(frontmatter, ""))}</View>}
        >
          <TextView
            document={{
              blocks: [
                {
                  type: "codeBlock",
                  language: props.block.language,
                  code: props.block.code,
                  // A match far to the right would stay out of view.
                  wrap: wrap() || props.at !== null,
                  content: props.found === null ? undefined : markedCode(props.block.code, props.found, props.at),
                },
              ],
            }}
            codeBlockLanguageLabel={false}
            codeBlockActions={[]}
            classes={{ codeBlock: "rounded-none border-0 bg-transparent", codeBlockCode: "px-[15px] pb-3.5 pt-2.5 font-mono", highlight: "bg-warning/30" }}
            styles={{ codeBlockCode: { fontSize: size(), lineHeight: Math.round(size() * 1.4) } }}
          />
        </If>
      </View>
    </If>
  );
}

/** A Mermaid block as the diagram it describes. Rust draws it. */
function Diagram(props: CodeProps & { source: boolean; onTurn: () => void }) {
  const drawn = signal<string | null>(null);
  const problem = signal<string | null>(null);
  effect(() => {
    let over = false;
    Files.diagram(props.block.code).then(
      (url) => {
        if (!over) drawn.set(url);
      },
      (error) => {
        if (!over) problem.set((error instanceof Error && error.message) || "The diagram could not be rendered.");
      },
    );
    return () => (over = true);
  });
  const source = () => (
    <TextView
      document={{ blocks: [{ type: "codeBlock", language: "mermaid", code: props.block.code, wrap: setting("wordWrap") }] }}
      codeBlockLanguageLabel={false}
      codeBlockActions={[]}
      classes={{ codeBlock: "rounded-lg border-0 bg-input/32", codeBlockCode: "px-3.5 py-3 font-mono text-xs" }}
    />
  );
  return (
    <View class="w-full gap-1">
      <View class="select-none flex-row justify-end gap-0.5" role="toolbar" accessibilityLabel="Diagram actions">
        <Button
          variant="ghost-muted"
          size="icon-xs"
          icon={props.source ? "workflow" : "code-xml"}
          accessibilityLabel={props.source ? "Show diagram" : "Show code"}
          hint={props.source ? "Show diagram" : "Show code"}
          onPress={props.onTurn}
        />
        <CopyButton text={() => props.block.code} label="Copy code" />
      </View>
      <If when={problem()}>{(problem) => <Quiet failed>{`Unable to render diagram: ${problem()}`}</Quiet>}</If>
      <If when={!props.source && problem() === null ? drawn() : null} else={source()}>
        {(url) => (
          <View
            role="button"
            class="max-w-full self-center rounded-lg focus-visible:ring-2 focus-visible:ring-ring"
            accessibilityLabel="Expand diagram"
            onPress={() => show(props.view, { kind: "web", at: url(), name: "Mermaid diagram" })}
          >
            <Image src={url()} class="max-w-full object-contain" />
          </View>
        )}
      </If>
    </View>
  );
}
