// A settings page drawn from the catalogue: its sections in order, each with its rows.
import { effect, signal, Text, View, type JSX } from "nsh";
import type { SettingsPage } from "../../shell/api";
import { Button, cx, ScrollArea, SettingsGroup } from "../../ui";
import { catalogue } from "./catalogue";
import type { Entry, Section } from "./catalogue/types";
import { DamagedFiles } from "./damaged-file";
import { revealed } from "./reveal";
import { SettingRow } from "./row";
import { ScopeBar } from "./ScopeBar";

/** The column every settings page is. */
export function PageColumn(props: { children: JSX.Element; wide?: boolean }) {
  return (
    <ScrollArea contentClass="items-center px-5 pb-10 pt-4">
      <View class={cx("w-full gap-7", props.wide ? "max-w-240" : "max-w-212")}>{props.children}</View>
    </ScrollArea>
  );
}

/** Rows a page draws itself, by the entry's id. */
export type CustomRows = Partial<Record<string, (entry: Entry) => JSX.Element>>;

function Rows(props: { entries: readonly Entry[]; custom?: CustomRows }) {
  return props.entries.map((entry) => props.custom?.[entry.id]?.(entry) ?? <SettingRow entry={entry} />);
}

export function CatalogueSection(props: { section: Section; custom?: CustomRows; hidden?: (entry: Entry) => boolean }) {
  const shown = () => props.section.entries.filter((entry) => !entry.advanced && !props.hidden?.(entry));
  const advanced = props.section.entries.filter((entry) => entry.advanced);
  const open = signal(false);
  effect(() => {
    if (advanced.some((entry) => entry.id === revealed())) open.set(true);
  });
  return (
    <SettingsGroup title={props.section.title} description={props.section.description}>
      <Each of={shown()} key={(entry) => entry.id}>
        {(entry) => props.custom?.[entry().id]?.(entry()) ?? <SettingRow entry={entry()} />}
      </Each>
      {advanced.length > 0 ? (
        <View class="border-t border-border first:border-t-0">
          <View class="px-2 py-1">
            <Button
              variant="ghost-muted"
              size="sm"
              class="self-start"
              icon={open() ? "chevron-down" : "chevron-right"}
              label="Advanced"
              expanded={open()}
              accessibilityLabel={`Advanced settings of ${props.section.title}`}
              onPress={() => open.update((value) => !value)}
            />
          </View>
          <If when={open()}>
            <View class="border-t border-border">
              <Rows entries={advanced} custom={props.custom} />
            </View>
          </If>
        </View>
      ) : null}
    </SettingsGroup>
  );
}

export interface CataloguePageProps {
  page: SettingsPage;
  custom?: CustomRows;
  hidden?: (entry: Entry) => boolean;
  /** Above and below the sections of the catalogue. */
  before?: JSX.Element;
  after?: JSX.Element;
  /** Some settings here belong to servers, so the page says whose they are. "servers": no project can differ. */
  scoped?: "projects" | "servers";
}

export function CataloguePage(props: CataloguePageProps) {
  const sections = catalogue.find((entry) => entry.page === props.page)?.sections ?? [];
  return (
    <PageColumn>
      <If when={props.scoped}><ScopeBar projects={props.scoped === "projects"} /></If>
      <If when={props.scoped}><DamagedFiles /></If>
      {props.before}
      {sections.map((section) => (
        <CatalogueSection section={section} custom={props.custom} hidden={props.hidden} />
      ))}
      {props.after}
    </PageColumn>
  );
}

/** A line of small text between groups. */
export const Hint = (props: { children: string }) => <Text class="px-1 text-xs text-muted-foreground">{props.children}</Text>;
