// The notices of everything Vanish is built from.
import { List, signal, Text, untracked, View } from "nsh";
import { Button as Press } from "nsh/base";
import type { LicenseRow } from "vanish-native";
import { Button, cx, EmptyState, focusRing, Icon, SearchInput } from "../../ui";
import { openWebPage } from "./accounts/parts";
import { PageColumn } from "./page";
import { settingsData } from "./source";

function Notice(props: { row: LicenseRow; open: boolean; first: boolean; last: boolean; onPress: () => void }) {
  return (
    <View class={cx("border-x border-t border-border bg-card", props.first && "rounded-t-2xl", props.last && "rounded-b-2xl border-b")}>
      <View class="min-h-12 flex-row items-center gap-2 px-3 py-1.5">
        <Press class={cx("min-w-0 flex-1 flex-row items-center gap-2 rounded-md px-1 py-1", focusRing)} accessibilityLabel={`Notice of ${props.row.name} ${props.row.version}`} expanded={props.open} onPress={props.onPress}>
          <Icon name={props.open ? "chevron-down" : "chevron-right"} />
          <View class="min-w-0 flex-1 gap-0.5">
            <View class="flex-row items-baseline gap-1.5">
              <Text class="min-w-0 shrink text-sm font-medium text-foreground truncate">{props.row.name}</Text>
              <Text class="font-mono text-xs text-muted-foreground">{props.row.version}</Text>
            </View>
            <Text class="text-xs text-muted-foreground truncate">{`${props.row.license} · ${props.row.parts}`}</Text>
          </View>
        </Press>
        <If when={props.row.url}>
          <Button variant="ghost-muted" size="icon-sm" icon="external-link" accessibilityLabel={`Open the source of ${props.row.name}`} hint="Source" onPress={() => void openWebPage(props.row.url)} />
        </If>
      </View>
      <If when={props.open}>
        <Text class="border-t border-border px-4 py-3 font-mono text-xs text-muted-foreground select-text">{settingsData().Licenses.text(untracked(() => props.row.key))}</Text>
      </If>
    </View>
  );
}

export function LicensesPage() {
  const query = signal("");
  const open = signal<string | null>(null);
  const found = () => settingsData().Licenses.find(query());
  const count = () => (found().rows.length === found().total ? `${found().total} notices` : `${found().rows.length} of ${found().total}`);
  return (
    <PageColumn>
      <View class="gap-3">
        <View class="flex-row items-center gap-3">
          <Text class="min-w-0 flex-1 px-4 text-base font-semibold text-foreground" role="header">Third-party notices</Text>
          <Text class="text-xs tabular-nums text-muted-foreground" accessibilityLiveRegion="polite">{count()}</Text>
          <SearchInput
            class="w-64"
            size="sm"
            accessibilityLabel="Search licenses"
            placeholder="Search licenses"
            value={query()}
            onChange={query.set}
            onKeyDown={(key) => {
              if (key === "Escape") query.set("");
            }}
          />
        </View>
        <If when={found().rows.length === 0}><EmptyState icon="search" title="No license matches" description="Try the name of a library or of a license." /></If>
        <List each={found().rows} viewport="parent" keyExtractor={(row) => row.key} accessibilityLabel="Third-party notices">
          {(row, index) => (
            <Notice row={row()} open={open() === row().key} first={index() === 0} last={index() === found().rows.length - 1} onPress={() => open.set(untracked(open) === row().key ? null : row().key)} />
          )}
        </List>
      </View>
    </PageColumn>
  );
}
