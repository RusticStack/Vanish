// What a tab shows in place of a page: where to go at first, and why an address did not open.
import { openUrl, signal, Text, untracked, View, type JSX } from "nsh";
import { Browser, BrowserServers, type BrowserTab } from "vanish-native";
import { liveValue, timeAgo } from "../../shell/api";
import { Button, EmptyState, Icon, ListRow, ScrollArea, toast } from "../../ui";
import { forget, visits } from "./history";
import { problem } from "./problems";
import { saveDownload } from "./stage";
import type { Session } from "./state";

const RECENT = 8;

export async function openOutside(url: string) {
  const { opened } = await openUrl(url).catch(() => ({ opened: false }));
  if (!opened) toast({ type: "error", title: "Unable to open link in browser", description: url });
}

function Section(props: { title: string; description?: string; children: JSX.Element }) {
  return (
    <View class="gap-1">
      <View class="gap-0.5 px-2.5 pb-1">
        <Text class="text-sm font-medium text-foreground" role="header">
          {props.title}
        </Text>
        <If when={props.description}>{(description) => <Text class="text-xs text-muted-foreground">{description()}</Text>}</If>
      </View>
      {props.children}
    </View>
  );
}

/** The pages used last and the servers that run now. */
export function Start(props: { session: Session; disabled: boolean; onOpen: (url: string) => void }) {
  const { home, history } = untracked(() => props.session);
  const servers = liveValue(new BrowserServers(home.server, home.project));
  const recent = () => visits(history).slice(0, RECENT);
  const open = (url: string) => {
    if (!props.disabled) props.onOpen(url);
  };
  return (
    <View class="absolute inset-0 bg-background">
      <If
        when={servers().length > 0 || recent().length > 0}
        else={
          <EmptyState
            icon="globe"
            title="No preview yet"
            description="Type a URL above, or run a dev script. Local servers this thread starts will show up here automatically."
          />
        }
      >
        <ScrollArea contentClass="items-center px-4 py-8">
          <View class="w-full max-w-128 gap-7">
            <If when={recent().length > 0}>
              <Section title="Recently used">
                <Each of={recent()} key={(visit) => visit.key}>
                  {(visit) => {
                    const name = () => visit().title || visit().label;
                    return (
                      <ListRow
                        title={name()}
                        subtitle={visit().title ? visit().label : undefined}
                        icon="globe"
                        accessibilityLabel={`Open ${name()}`}
                        onPress={() => open(visit().url)}
                        trailing={
                          <View class="flex-row items-center gap-1">
                            <Text class="text-xs text-muted-foreground">{timeAgo(visit().at)}</Text>
                            <Button variant="ghost-muted" size="icon-xs" icon="x" accessibilityLabel={`Remove ${name()} from history`} onPress={() => forget(history, visit().key)} />
                          </View>
                        }
                      />
                    );
                  }}
                </Each>
              </Section>
            </If>
            <If when={servers().length > 0}>
              <Section title="Local servers" description="Select a live local server to open it in this browser tab.">
                <Each of={servers()} key={(server) => server.url}>
                  {(server) => <ListRow title={server().program || "Listening"} subtitle={server().place} icon="server" onPress={() => open(server().url)} />}
                </Each>
              </Section>
            </If>
          </View>
        </ScrollArea>
      </If>
    </View>
  );
}

const hostOf = (url: string) => Browser.visit(url)?.label ?? url;

function Notice(props: { icon: "globe" | "file"; title: string; lead: string; text: string; children?: JSX.Element; actions: JSX.Element }) {
  return (
    <View class="absolute inset-0 bg-background">
      <ScrollArea contentClass="items-center px-6 py-10">
        <View class="w-full max-w-128 gap-4" role="alert">
          <Icon name={props.icon} size="xl" />
          <View class="gap-1">
            <Text class="text-lg font-semibold text-foreground" role="header">
              {props.title}
            </Text>
            <Text class="text-sm text-muted-foreground">
              <Text class="font-medium text-foreground">{props.lead}</Text>
              {props.text}
            </Text>
          </View>
          {props.children}
          <View class="flex-row gap-2">{props.actions}</View>
        </View>
      </ScrollArea>
    </View>
  );
}

/** The address did not open. */
export function Unreachable(props: { tab: BrowserTab; disabled: boolean; onReload: () => void }) {
  const details = signal(false);
  const name = () => props.tab.failure?.name ?? "";
  return (
    <Notice
      icon="globe"
      title="This site can't be reached"
      lead={hostOf(props.tab.url)}
      text={`: ${problem(name())}.`}
      actions={
        <>
          <Button size="sm" label="Reload" disabled={props.disabled} onPress={() => props.onReload()} />
          <Button variant="outline" size="sm" label={details() ? "Hide details" : "Details"} expanded={details()} onPress={() => details.update((on) => !on)} />
        </>
      }
    >
      <If when={details()}>
        <View class="gap-1 rounded-lg border border-border bg-card p-3">
          <Text class="text-sm font-medium text-foreground">Try:</Text>
          <Text class="text-sm text-muted-foreground">Checking your connection</Text>
          <Text class="text-sm text-muted-foreground">Confirming the dev server is running</Text>
          <Text class="text-sm text-muted-foreground">Checking the proxy and the firewall</Text>
          <Text class="pt-2 font-mono text-xs text-muted-foreground">{name() || `ERR_${Math.abs(props.tab.failure?.code ?? 0) || "FAILED"}`}</Text>
        </View>
      </If>
    </Notice>
  );
}

/** The address was a file the browser does not show. */
export function NotShown(props: { session: Session; tab: BrowserTab }) {
  const file = () => props.tab.failure?.file;
  return (
    <Notice
      icon="file"
      title="This file can't be shown here"
      lead={file()?.name ?? "The file"}
      text={` from ${hostOf(props.tab.url)} was downloaded instead.`}
      actions={
        <>
          <If when={file()}>{(file) => <Button size="sm" icon="download" label="Download" onPress={() => saveDownload(props.session.home, props.tab.id, file())} />}</If>
          <Button variant="outline" size="sm" icon="external-link" label="Open in browser" onPress={() => void openOutside(props.tab.url)} />
        </>
      }
    />
  );
}
