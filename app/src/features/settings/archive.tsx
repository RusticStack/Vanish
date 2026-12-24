// Threads that were put away: bring one back, or delete it for good.
import { effect, List, signal, Text, untracked, View } from "nsh";
import type { ArchivedRow, ArchiveView } from "vanish-native";
import { attempt, client, confirm, setting } from "../../shell/api";
import { Button, ContextMenu, cx, EmptyState, ProjectIcon, SearchInput, SettingsGroup } from "../../ui";
import { useNow } from "./accounts/parts";
import { ago } from "./accounts/words";
import { PageColumn } from "./page";
import { scope } from "./scope";
import { ScopeBar } from "./ScopeBar";
import { FailedRow, LoadingRows } from "./servers";
import { settingsData } from "./source";

function Project(props: { row: ArchivedRow }) {
  return (
    <View class="flex-row items-center gap-2 px-4 pb-3 pt-7">
      <ProjectIcon name={props.row.title} src={props.row.picture ?? undefined} mark={props.row.mark} />
      <Text class="min-w-0 flex-1 text-base font-semibold text-foreground truncate" role="header">{props.row.title}</Text>
    </View>
  );
}

function ThreadLine(props: { row: ArchivedRow; first: boolean; now: number }) {
  const data = settingsData().Archive;
  const busy = signal(false);
  const run = async (failure: string, work: () => Promise<void>) => {
    if (untracked(busy)) return;
    busy.set(true);
    await attempt(failure, work());
    busy.set(false);
  };
  const unarchive = () => run("Could not bring the thread back", () => data.unarchive(props.row.server, props.row.thread!));
  const remove = async () => {
    const { server, thread, title } = untracked(() => props.row);
    if (setting("confirmThreadDelete") && !(await confirm({ title: `Delete "${title}"?`, description: "Its messages go for good. This cannot be undone.", confirmLabel: "Delete thread", destructive: true }))) return;
    await run("Could not delete the thread", () => data.remove(server, thread!));
  };
  return (
    <ContextMenu
      items={[
        { label: "Unarchive", icon: "archive-x", onSelect: () => void unarchive() },
        { label: "Delete", icon: "trash-2", destructive: true, onSelect: () => void remove() },
      ]}
      trigger={
        <View
          class={cx("min-h-16 flex-row items-center gap-3 border-x border-t border-border bg-card px-4 py-2.5", props.first && "rounded-t-2xl", props.row.last && "rounded-b-2xl border-b")}
          role="group"
          accessibilityLabel={props.row.title}
        >
          <View class="min-w-0 flex-1 gap-0.5">
            <Text class="text-sm font-medium text-foreground truncate">{props.row.title}</Text>
            <Text class="text-xs text-muted-foreground truncate">{`${props.row.place ? `${props.row.place} · ` : ""}Archived ${ago(props.row.archivedAt, props.now)} · Created ${ago(props.row.createdAt, props.now)}`}</Text>
          </View>
          <Button variant="outline" size="icon-sm" icon="archive-x" accessibilityLabel={`Unarchive ${props.row.title}`} hint="Unarchive" disabled={busy()} onPress={() => void unarchive()} />
          <Button variant="destructive-outline" size="icon-sm" icon="trash-2" accessibilityLabel={`Delete ${props.row.title}`} hint="Delete" disabled={busy()} onPress={() => void remove()} />
        </View>
      }
    />
  );
}

export function ArchivePage() {
  const data = settingsData().Archive;
  const query = signal("");
  const view = signal<ArchiveView>({ rows: [], total: 0, loading: true, problems: [] });
  const now = useNow();
  effect(() => {
    data.onChange(scope(), query(), view.set);
  });
  const nothing = () => view().total === 0 && !view().loading && view().problems.length === 0;
  return (
    <PageColumn>
      <If when={client().connections().length > 1 || client().projects().length > 1}><ScopeBar /></If>
      <Each of={view().problems} key={(problem) => problem}>
        {(problem) => (
          <SettingsGroup>
            <FailedRow title="Could not load all archived threads" error={problem()} onRetry={data.retry} />
          </SettingsGroup>
        )}
      </Each>
      <If when={nothing()}>
        <SettingsGroup>
          <EmptyState icon="archive" title="No archived threads" description="Threads you archive from the sidebar stay here, and you can bring them back at any time." />
        </SettingsGroup>
      </If>
      <If when={view().loading && view().total === 0}>
        <SettingsGroup><LoadingRows rows={4} /></SettingsGroup>
      </If>
      <If when={view().total > 0}>
        <View>
          <SearchInput
            accessibilityLabel="Search archived threads"
            placeholder="Search archived threads"
            value={query()}
            onChange={query.set}
            onKeyDown={(key) => {
              if (key === "Escape") query.set("");
            }}
          />
          <If when={view().rows.length === 0}>
            <EmptyState icon="search" title="No matching archived threads" description="Try another title, project or server." />
          </If>
          <List each={view().rows} viewport="parent" keyExtractor={(row) => row.key} accessibilityLabel="Archived threads">
            {(row, index) => (
              <If when={row().thread} else={<Project row={row()} />}>
                <ThreadLine row={row()} first={!view().rows[index() - 1]?.thread} now={now()} />
              </If>
            )}
          </List>
        </View>
      </If>
    </PageColumn>
  );
}
