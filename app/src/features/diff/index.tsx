// The diff panel: what changed on the branch, since the last commit, in a commit or a turn.
import { batch, computed, effect, linkedSignal, signal, Text, untracked, View } from "nsh";
import type { ComparisonInput } from "vanish-native";
import { Button, EmptyState, onePage, ScrollArea, Skeleton, Split, SplitPanel } from "../../ui";
import { chatFolder, copyReference, findProject, findThread, providePageBack, registerCommands, setting, type PanelProps } from "../../shell/api";
import { chatRepositories } from "../../shell/git";
import { Code, type CodeControl } from "./code";
import { comparing, type Shown } from "./comparison";
import { FileTree } from "./file-tree";
import { choice, hideTests, setHideTests, setTreeOpen, setTreeWidth, takeWanted, TREE, treeOpen, treeWidth, whitespaceHidden, type DiffScope } from "./state";
import { Toolbar } from "./toolbar";

export { TurnOpening } from "./opening";

const loading: Record<ComparisonInput["kind"], string> = {
  toolCall: "Loading tool call diff...",
  turn: "Loading checkpoint diff...",
  workingTree: "Loading uncommitted changes...",
  commit: "Loading commit...",
  branch: "Loading changes...",
};

export function DiffPanel(props: PanelProps) {
  return (
    <If when={props.chat} else={<Message text="Select a thread to inspect turn diffs." />}>
      {(chat) => <Panel {...props} chat={chat()} />}
    </If>
  );
}

function Panel(props: PanelProps & { chat: NonNullable<PanelProps["chat"]> }) {
  let code: CodeControl | undefined;

  const thread = () => findThread(props.chat);
  const folder = chatFolder(
    () => props.chat,
    () => thread()?.projectId ?? null,
    () => props.chat.server,
  );
  // The folder Git is asked about: the chat's own, or another repository it works in.
  const others = chatRepositories(() => props.chat);
  const repository = computed(() => {
    const place = folder();
    if (!place?.path) return null;
    const chosen = others().find((other) => other.path === now().repository);
    return chosen?.path ?? (place.repository ? place.path : place.repository === false ? (others()[0]?.path ?? null) : null);
  });
  const wrap = signal(setting("wordWrap"));
  const blank = () => whitespaceHidden() ?? setting("diffIgnoreWhitespace");
  const now = () => choice(props.chat);

  // "Latest turn" follows the newest one; without any it is the same as "Changes".
  const scope = computed<DiffScope>(() => {
    const { scope } = now();
    if (scope.kind !== "latest-turn") return scope;
    const newest = folder()?.turns[0];
    return newest ? { kind: "turn", turn: newest.number } : { kind: "changes" };
  });
  const missingTurn = () => {
    const at = scope();
    return at.kind === "turn" && folder()?.ready === true && folder()?.turns.length === 0;
  };
  const input = computed<ComparisonInput | null>(() => {
    const at = scope();
    const place = folder();
    if (!place || missingTurn()) return null;
    // Whether "Latest turn" is one is known when the chat was read.
    if (now().scope.kind === "latest-turn" && !place.ready) return null;
    const git = at.kind === "changes" || at.kind === "uncommitted" || at.kind === "commit";
    const root = git ? repository() : place.path;
    if (git && !root) return null;
    return {
      server: props.chat.server,
      folder: root ?? "",
      thread: props.chat.thread,
      kind: ({ changes: "branch", uncommitted: "workingTree", commit: "commit", turn: "turn", "latest-turn": "turn", "tool-call": "toolCall" } as const)[at.kind],
      base: at.kind === "changes" ? now().base : null,
      commit: at.kind === "commit" ? at.sha : null,
      turn: at.kind === "turn" ? at.turn : null,
      item: at.kind === "tool-call" ? at.item : null,
      repository: at.kind === "turn" ? now().repository : null,
      ignoreWhitespace: blank(),
      open: !setting("diffFilesCollapsed"),
      hideTests: hideTests(),
    };
  });
  const shown = comparing(input);
  const state = () => shown()?.state() ?? null;

  effect(() => {
    const on = shown();
    const hide = hideTests();
    if (on) untracked(() => on.rust.setHideTests(hide));
  });

  const title = () => {
    const at = scope();
    if (at.kind === "changes") return "Changes";
    if (at.kind === "uncommitted") return "Uncommitted";
    if (at.kind === "tool-call") return "Tool call";
    if (at.kind === "commit") return state()?.title ?? "Commit";
    if (at.kind !== "turn") return "Latest turn";
    return folder()?.turns[0]?.number === at.turn ? "Latest turn" : `Turn ${at.turn}`;
  };
  // What a comment says it is about.
  const section = () => {
    const at = scope();
    if (at.kind === "uncommitted") return { id: "unstaged", title: "Uncommitted" };
    if (at.kind === "commit") return { id: `commit:${at.sha}`, title: state()?.title ?? `Commit ${at.sha.slice(0, 7)}` };
    if (at.kind === "turn") return { id: `turn:${at.turn}`, title: `Turn ${at.turn}` };
    if (at.kind === "tool-call") return { id: `tool-call:${props.chat.thread}:${at.item}`, title: "Tool call" };
    return { id: "branch", title: "Changes" };
  };

  // Another repository than the chat's folder: the paths are from there.
  const root = () => {
    const at = scope();
    if (at.kind === "tool-call") return null;
    const of = at.kind === "turn" ? (state()?.repositories.some((part) => part.path === now().repository) ? now().repository : null) : repository();
    return of === folder()?.path ? null : of;
  };

  const revealed = linkedSignal<string | null>(() => (scope(), null));
  const reveal = (path: string) => {
    revealed.set(path);
    if (!onePage()) return code?.reveal(path);
    setTreeOpen(false);
    requestAnimationFrame(() => code?.reveal(path));
  };
  if (onePage()) setTreeOpen(true);
  providePageBack(untracked(() => props.surface.id), () => (treeOpen() || state()?.files === 0 ? null : () => setTreeOpen(true)));
  // A file asked for from outside, once its comparison is there.
  effect(() => {
    if (state()?.phase !== "ready") return;
    const path = takeWanted(props.chat);
    if (path) requestAnimationFrame(() => reveal(path));
  });

  const reference = computed(() => {
    const at = scope();
    if (at.kind === "commit") return { text: at.sha, what: "Commit SHA" };
    const path = at.kind === "turn" ? revealed() : null;
    return path === null ? null : { text: folder()?.windows ? path.replaceAll("/", "\\") : path, what: "File path" };
  });
  registerCommands([{ id: "preview.find", run: () => code?.find() }]);
  registerCommands(
    [
      {
        id: "thread.copyReference",
        get title() {
          return reference()?.what === "Commit SHA" ? "Copy commit SHA" : "Copy file path";
        },
        icon: "copy",
        run: () => {
          const now = untracked(reference);
          if (now) void copyReference(now.text, now.what);
        },
      },
    ],
    () => reference() !== null,
  );

  const problem = () => {
    const place = folder();
    if (!place) return null;
    const at = scope();
    if (place.repository === false && others().length === 0 && at.kind !== "tool-call") return "Turn diffs are unavailable because this project is not a git repository.";
    if (missingTurn()) return "No completed turns yet.";
    return null;
  };

  return (
    <View class="min-h-0 flex-1">
      <If when={folder()}>
        {(place) => (
        <Toolbar
          chat={props.chat}
          folder={place()}
          repository={repository()}
          others={others()}
          project={findProject(props.chat.server, thread()?.projectId ?? null)?.title ?? "Project folder"}
          scope={scope()}
          title={title()}
          state={state()}
          wrap={wrap()}
          whitespaceHidden={blank()}
          onWrap={wrap.set}
          onWhitespace={(hidden) => whitespaceHidden.set(hidden)}
          onRefresh={() => shown()?.rust.refresh()}
          onFoldAll={(open) => shown()?.rust.setAllOpen(open)}
        />
        )}
      </If>
      <If when={problem() === null} else={<Message text={problem() ?? ""} />}>
        <Each of={shown() ? [shown()!] : []} key={(on) => on.key}>
          {(on) => (
            <Comparison
              {...props}
              chat={props.chat}
              shown={on()}
              wrap={wrap()}
              section={section()}
              windows={folder()?.windows ?? false}
              root={root()}
              label={loading[untracked(input)?.kind ?? "branch"]}
              control={(control) => (code = control)}
              onOpen={reveal}
            />
          )}
        </Each>
        <If when={shown() === null}>
          <Loading label="Checking file access..." />
        </If>
      </If>
    </View>
  );
}

function Comparison(
  props: PanelProps & {
    chat: NonNullable<PanelProps["chat"]>;
    shown: Shown;
    wrap: boolean;
    section: { id: string; title: string };
    windows: boolean;
    root: string | null;
    label: string;
    control: (control: CodeControl) => void;
    onOpen: (path: string) => void;
  },
) {
  const state = props.shown.state;
  const phase = computed(() => state().phase);
  const none = computed(() => state().files === 0);
  const tests = () => state().tests;
  const withTree = computed(() => treeOpen() && phase() === "ready" && !none());
  const body = () => {
    if (phase() === "loading") return <Loading label={props.label} />;
    if (phase() === "failed") {
      return (
        <EmptyState
          icon="triangle-alert"
          title="The changes could not be loaded"
          description={state().message ?? "The environment request failed."}
          actions={<Button variant="outline" size="sm" label="Retry" onPress={() => props.shown.rust.refresh()} />}
        />
      );
    }
    if (phase() === "raw") return <Raw reason={state().message ?? ""} text={props.shown.rust.text()} />;
    if (none()) {
      return (
        <If when={tests() > 0} else={<Message text="No net changes in this selection." />}>
          <View class="flex-1 items-center justify-center gap-2 px-5">
            <Text class="text-center text-xs text-muted-foreground">{`${tests()} test ${tests() === 1 ? "file" : "files"} hidden`}</Text>
            <Button variant="link" size="xs" label="Show test files" onPress={() => setHideTests(false)} />
          </View>
        </If>
      );
    }
    return <Code chat={props.chat} shown={props.shown} wrap={props.wrap} section={props.section} windows={props.windows} root={props.root} control={props.control} />;
  };
  return (
    <View class="min-h-0 flex-1">
      <If when={state().notice}>
        {(notice) => (
          <View class="border-b border-border bg-muted px-3 py-1.5" accessibilityLiveRegion="polite">
            <Text class="text-2xs text-muted-foreground">{notice()}</Text>
          </View>
        )}
      </If>
      {onePage() ? (
        <>
          <View class={withTree() ? "hidden" : "min-h-0 flex-1"}>{body()}</View>
          <If when={withTree()}>
            <FileTree shown={props.shown} onOpen={props.onOpen} />
          </If>
        </>
      ) : (
        <Split onResize={(sizes) => batch(() => sizes[1] && setTreeWidth(sizes[1]))}>
          <SplitPanel minSize={256}>{body()}</SplitPanel>
          <SplitPanel size={untracked(treeWidth)} minSize={TREE.min} maxSize={TREE.max} visible={withTree()}>
            <If when={withTree()}>
              <FileTree shown={props.shown} onOpen={props.onOpen} />
            </If>
          </SplitPanel>
        </Split>
      )}
    </View>
  );
}

const Message = (props: { text: string }) => (
  <View class="flex-1 items-center justify-center px-5">
    <Text class="text-center text-xs text-muted-foreground">{props.text}</Text>
  </View>
);

/** The shape of a diff. */
function Loading(props: { label: string }) {
  const Name = (bar: { width: string }) => (
    <View class="h-5 flex-row items-center gap-2 px-2">
      <Skeleton class="size-3" />
      <Skeleton class={`h-3 ${bar.width}`} />
      <View class="flex-1" />
      <Skeleton class="h-3 w-5" />
      <Skeleton class="h-3 w-5" />
    </View>
  );
  return (
    <View class="flex-1 gap-2 px-1 pt-1" accessible role="progressbar" accessibilityLabel={props.label} accessibilityLiveRegion="polite">
      <Name width="w-64" />
      <View class="gap-2 px-6 py-1">
        <Skeleton class="h-3 w-24" />
        <Skeleton class="h-3 w-3/5" />
        <Skeleton class="h-3 w-4/5" />
        <Skeleton class="h-3 w-2/5" />
      </View>
      <Name width="w-52" />
      <Name width="w-72" />
      <Text class="px-2 pt-2 text-xs text-muted-foreground">{props.label}</Text>
    </View>
  );
}

function Raw(props: { reason: string; text: string }) {
  return (
    <View class="min-h-0 flex-1 gap-2 p-3">
      <Text class="text-2xs text-muted-foreground">{props.reason}</Text>
      <ScrollArea class="min-h-0 flex-1 rounded-md border border-border bg-code" contentClass="p-3">
        <View selectable>
          <Text class="font-mono text-2xs text-foreground">{props.text}</Text>
        </View>
      </ScrollArea>
    </View>
  );
}
