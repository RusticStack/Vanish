// The row above a comparison: what is compared, its totals and how it is shown.
import { signal, Text, View } from "nsh";
import { Diffs, type ChatFolderState, type CommitList, type ComparisonState } from "vanish-native";
import { Button, Icon, Menu, Tabs, tooltip, type MenuEntry } from "../../ui";
import { clockTime, DiffStat, setSetting, setting, timeAgo, type ChatRef } from "../../shell/api";
import { BasePicker } from "./base-picker";
import { choice, choose, hideTests, setHideTests, setTreeOpen, treeOpen, type DiffScope } from "./state";

const sha7 = (sha: string) => sha.slice(0, 7);

export interface ToolbarProps {
  chat: ChatRef;
  folder: ChatFolderState;
  /** What is shown now: "latest-turn" without a turn is "changes". */
  scope: DiffScope;
  title: string;
  state: ComparisonState | null;
  wrap: boolean;
  whitespaceHidden: boolean;
  onWrap: (wrap: boolean) => void;
  onWhitespace: (hidden: boolean) => void;
  onRefresh: () => void;
  onFoldAll: (open: boolean) => void;
}

export function Toolbar(props: ToolbarProps) {
  const width = signal(0);
  const commits = signal<CommitList | null>(null);
  const failure = signal<string | null>(null);
  const path = () => props.folder.path ?? "";
  const git = () => props.scope.kind === "changes" || props.scope.kind === "uncommitted" || props.scope.kind === "commit";
  const pick = (scope: DiffScope) => choose(props.chat, { scope });

  const readCommits = () => {
    if (!props.folder.repository) return;
    Diffs.commits(props.chat.server, path(), choice(props.chat).base).then(
      (list) => {
        failure.set(null);
        commits.set(list);
      },
      (error) => failure.set(error instanceof Error ? error.message : String(error)),
    );
  };

  const commitItems = (): MenuEntry[] => {
    const list = commits();
    const note = (label: string): MenuEntry => ({ label, disabled: true });
    if (failure()) return [note(failure()!)];
    if (props.folder.access) return [note(props.folder.access)];
    if (!list) return [note("Loading commits...")];
    if (list.commits.length === 0) return [note("No commits on this branch.")];
    const scope = props.scope;
    return [
      ...list.commits.map((commit): MenuEntry => {
        const chosen = scope.kind === "commit" && scope.sha === commit.sha;
        return {
          label: commit.subject,
          detail: `${timeAgo(commit.at)} · ${sha7(commit.sha)}`,
          checked: chosen,
          onSelect: () => pick(chosen ? { kind: "changes" } : { kind: "commit", sha: commit.sha }),
        };
      }),
      list.more && note(`Showing latest ${list.commits.length} commits`),
    ];
  };

  const items = (): MenuEntry[] => {
    const turns = props.folder.turns;
    const scope = props.scope;
    const latest = scope.kind === "turn" && turns[0]?.number === scope.turn;
    return [
      props.folder.repository !== false && { label: "Changes", checked: scope.kind === "changes", onSelect: () => pick({ kind: "changes" }) },
      props.folder.repository !== false && { label: "Uncommitted", checked: scope.kind === "uncommitted", onSelect: () => pick({ kind: "uncommitted" }) },
      turns.length > 0 && { label: "Latest turn", checked: latest, onSelect: () => pick({ kind: "latest-turn" }) },
      turns.length > 0 && {
        label: "Turn",
        items: turns.map((turn) => ({
          label: `Turn ${turn.number}`,
          detail: clockTime(turn.at),
          checked: scope.kind === "turn" && scope.turn === turn.number,
          onSelect: () => pick({ kind: "turn", turn: turn.number }),
        })),
      },
      props.folder.repository !== false && { label: "Commits", items: commitItems() },
    ];
  };

  const refs = () => ({ head: props.state?.head ?? props.folder.branch ?? "HEAD", base: props.state?.base ?? "" });
  const files = () => props.state?.files ?? 0;
  const narrow = () => width() > 0 && width() < 480;

  return (
    <View
      class="flex-row items-center gap-2 px-2 pb-2 pt-1.5"
      role="toolbar"
      accessibilityLabel="Diff"
      onLayout={(event) => width.set(event.bounds.size.width)}
    >
      <View class="min-w-0 flex-1 flex-row items-center gap-1.5">
        <Menu
          items={items()}
          onOpenChange={(open) => open && readCommits()}
          trigger={
            <Button variant="secondary" size="xs" class="max-w-52 shrink" trailingIcon="chevron-down" label={props.title} accessibilityLabel={`Diff scope: ${props.title}`} />
          }
        />
        {props.scope.kind === "commit" ? <Text class="font-mono text-xs text-muted-foreground">{sha7(props.scope.sha)}</Text> : null}
        {props.scope.kind === "changes" && props.folder.repository ? (
          <View class="min-w-0 shrink flex-row items-center gap-1.5" accessibilityLabel={`Comparing ${refs().head} against ${refs().base || "the default branch"}`}>
            <View class="min-w-0 shrink flex-row items-center gap-1.5" tooltip={tooltip(`${refs().head} → ${refs().base || "automatic"}`)}>
              {narrow() ? (
                <Text class="text-xs text-muted-foreground">vs</Text>
              ) : (
                <>
                  <Text class="max-w-48 min-w-0 shrink truncate text-xs text-muted-foreground">{refs().head}</Text>
                  <Icon name="arrow-right" size="xs" />
                </>
              )}
            </View>
            <BasePicker
              server={props.chat.server}
              folder={path()}
              chosen={choice(props.chat).base}
              shown={choice(props.chat).base ?? refs().base}
              onChoose={(base) => choose(props.chat, { base })}
            />
          </View>
        ) : null}
      </View>
      <View class="shrink-0 flex-row items-center gap-0.5">
        {files() > 0 ? <DiffStat class="mr-1" added={props.state!.added} deleted={props.state!.deleted} /> : null}
        {git() && props.folder.repository ? (
          <Button
            variant="ghost"
            size="icon-xs"
            icon="refresh-cw"
            loading={props.state?.refreshing}
            accessibilityLabel={props.state?.refreshing ? "Refreshing diff" : "Refresh diff"}
            hint={props.state?.refreshing ? "Refreshing diff…" : "Refresh diff"}
            onPress={() => props.onRefresh()}
          />
        ) : null}
        {files() > 0 ? (
          <Button
            variant="ghost"
            size="icon-xs"
            icon={props.state!.anyOpen ? "chevrons-down-up" : "chevrons-up-down"}
            accessibilityLabel={props.state!.anyOpen ? "Collapse all files" : "Expand all files"}
            hint={props.state!.anyOpen ? "Collapse all files" : "Expand all files"}
            onPress={() => props.onFoldAll(!props.state!.anyOpen)}
          />
        ) : null}
        <View class="flex-row gap-0.5 rounded-lg bg-input/40 p-0.5" role="group" accessibilityLabel="Diff layout">
          <Button variant="ghost" size="icon-micro" icon="rows-3" selected={setting("diffLayout") === "stacked"} accessibilityLabel="Stacked diff view" hint="Stacked" onPress={() => setSetting("diffLayout", "stacked")} />
          <Button variant="ghost" size="icon-micro" icon="columns-2" selected={setting("diffLayout") === "split"} accessibilityLabel="Split diff view" hint="Side by side" onPress={() => setSetting("diffLayout", "split")} />
        </View>
        <Button
          variant="ghost"
          size="icon-xs"
          icon="text-wrap"
          selected={props.wrap}
          accessibilityLabel={props.wrap ? "Disable diff line wrapping" : "Enable diff line wrapping"}
          hint={props.wrap ? "Disable line wrapping" : "Enable line wrapping"}
          onPress={() => props.onWrap(!props.wrap)}
        />
        <Button
          variant="ghost"
          size="icon-xs"
          icon="pilcrow"
          selected={props.whitespaceHidden}
          accessibilityLabel={props.whitespaceHidden ? "Show whitespace changes" : "Hide whitespace changes"}
          hint={props.whitespaceHidden ? "Show whitespace changes" : "Hide whitespace changes"}
          onPress={() => props.onWhitespace(!props.whitespaceHidden)}
        />
        {props.state && props.state.tests > 0 ? (
          <Button
            variant="ghost"
            size="icon-xs"
            icon="flask-conical-off"
            selected={hideTests()}
            accessibilityLabel="Hide test files"
            hint={hideTests() ? `Show ${props.state.tests} hidden test ${props.state.tests === 1 ? "file" : "files"}` : "Hide test files"}
            onPress={() => setHideTests(!hideTests())}
          />
        ) : null}
        {files() > 0 ? (
          <Button
            variant="ghost"
            size="icon-xs"
            icon="folder-tree"
            selected={treeOpen()}
            accessibilityLabel={treeOpen() ? "Hide file tree" : "Show file tree"}
            hint={treeOpen() ? "Hide file tree" : "Show file tree"}
            onPress={() => setTreeOpen(!treeOpen())}
          />
        ) : null}
      </View>
    </View>
  );
}
