// Parts of a page that belong to one server each.
import { effect, signal, untracked, View, type JSX } from "nsh";
import { client, type Connection } from "../../shell/api";
import { Button, SettingsGroup, SettingsRow, Skeleton } from "../../ui";
import { scope } from "./scope";

/** The servers the page is about: the chosen one, or all. */
export const serversInView = (): readonly Connection[] => {
  const { server } = scope();
  return client().connections().filter((connection) => !server || connection.server === server);
};

/** A group for each server in view. Its title names the server when there are several. */
export function EachServer(props: { title: string; description?: string; actions?: (server: string) => JSX.Element; children: (server: string) => JSX.Element }) {
  return (
    <Each of={serversInView()} key={(connection) => connection.server}>
      {(connection) => {
        const server = untracked(connection).server;
        return (
          <SettingsGroup
            title={client().connections().length > 1 ? `${props.title} on ${connection().label}` : props.title}
            description={props.description}
            actions={connection().connected ? props.actions?.(server) : undefined}
          >
            {connection().connected ? props.children(server) : <AwayRow label={connection().label} />}
          </SettingsGroup>
        );
      }}
    </Each>
  );
}

export const AwayRow = (props: { label: string }) => (
  <SettingsRow title={`${props.label} is away`} description="This shows again when the connection is back." />
);

/** What stands in a group while its content is on the way. */
export function LoadingRows(props: { rows?: number }) {
  return Array.from({ length: props.rows ?? 1 }, () => (
    <View class="gap-2 border-t border-border px-4 py-3.5 first:border-t-0">
      <Skeleton class="h-3.5 w-48" />
      <Skeleton class="h-3 w-80 max-w-full" />
    </View>
  ));
}

export const FailedRow = (props: { title: string; error: string; onRetry: () => void }) => (
  <SettingsRow title={props.title} description={props.error}>
    <Button variant="outline" size="sm" label="Try again" onPress={props.onRetry} />
  </SettingsRow>
);

/** What stands in for an answer that is not there: why it did not come, or that it is on its way. */
export const Unanswered = (props: { title: string; error: string | null | undefined; rows?: number; onRetry: () => void }) => (
  <If when={props.error} else={<LoadingRows rows={props.rows} />}>
    {(error) => <FailedRow title={props.title} error={error()} onRetry={props.onRetry} />}
  </If>
);

interface PerServer<T> {
  now(server: string): T;
  onChange(server: string, listener: (value: T) => void): () => void;
}

/** What Rust keeps for a server, as a signal. */
export function serverValue<T>(source: PerServer<T>, server: () => string) {
  const value = signal<T>(source.now(untracked(server)));
  effect(() => {
    const at = server();
    untracked(() => value.set(source.now(at)));
    source.onChange(at, value.set);
  });
  return value;
}
