// The requests that came to a task's address, and what became of each.
import { List, signal, Text, View } from "nsh";
import { Button as Press } from "nsh/base";
import type { Delivery, TaskRow } from "vanish-native";
import { Badge, Button, cx, Dialog, focusRing, ScrollArea } from "../../../ui";
import { useNow } from "../accounts/parts";
import { ago } from "../accounts/words";
import { ask } from "../asked";
import { FailedRow, LoadingRows } from "../servers";
import { settingsData } from "../source";

const Block = (props: { title: string; text: string }) => (
  <View class="gap-1">
    <Text class="text-sm font-medium text-foreground">{props.title}</Text>
    <Text class="rounded-lg border border-border bg-muted px-3 py-2 font-mono text-xs text-foreground select-text">{props.text}</Text>
  </View>
);

function Detail(props: { server: string; task: string; delivery: Delivery }) {
  const now = useNow();
  const detail = ask(() => settingsData().Tasks.delivery(props.server, props.task, props.delivery.id));
  return (
    <If
      when={detail.value()}
      else={detail.error() ? <FailedRow title="Could not read the request" error={detail.error()!} onRetry={() => void detail.again()} /> : <LoadingRows rows={2} />}
    >
      {(shown) => (
        <View class="gap-4">
          <View class="flex-row flex-wrap items-center gap-2">
            <Badge variant={shown().tone} label={shown().label} />
            <Text class="text-xs text-muted-foreground">{`${shown().method} · ${ago(shown().at, now())}`}</Text>
            {shown().verified ? <Text class="text-xs text-success-foreground">Signature verified</Text> : null}
          </View>
          {shown().error ? <Text class="text-sm text-destructive-foreground">{shown().error}</Text> : null}
          <Block title={shown().promptTitle} text={shown().prompt} />
          {shown().missing ? <Text class="text-xs text-muted-foreground">{`The request held nothing for: ${shown().missing}`}</Text> : null}
          <Block title="Headers" text={shown().headers || "(none)"} />
          {shown().query ? <Block title="Query" text={shown().query} /> : null}
          <Block title={shown().bodyCut ? "Body, cut short" : "Body"} text={shown().body || "(empty)"} />
        </View>
      )}
    </If>
  );
}

export function Deliveries(props: { server: string; task: TaskRow; onClose: () => void }) {
  const now = useNow();
  const chosen = signal<Delivery | null>(null);
  const list = ask(() => settingsData().Tasks.deliveries(props.server, props.task.id));
  return (
    <Dialog
      open
      size="xl"
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
      title={`Requests to ${props.task.title}`}
      description="The newest requests to the address of this task."
      footer={
        <>
          {chosen() ? <Button variant="outline" label="Back" onPress={() => chosen.set(null)} /> : <Button variant="outline" label="Refresh" loading={list.busy()} onPress={() => void list.again()} />}
          <Button label="Done" onPress={props.onClose} />
        </>
      }
    >
      <ScrollArea class="max-h-112 min-h-0 shrink" contentClass="pb-1">
        <If
          when={chosen()}
          else={
            <If
              when={list.value()}
              else={list.error() ? <FailedRow title="Could not read the requests" error={list.error()!} onRetry={() => void list.again()} /> : <LoadingRows rows={3} />}
            >
              {(deliveries) =>
                deliveries().length === 0 ? (
                  <Text class="py-6 text-center text-sm text-muted-foreground">No requests yet.</Text>
                ) : (
                  <List each={deliveries()} viewport="parent" keyExtractor={(delivery) => delivery.id} accessibilityLabel="Requests">
                    {(delivery) => (
                      <Press
                        class={cx("min-h-10 flex-row items-center gap-3 rounded-lg px-2 hover:bg-accent", focusRing)}
                        accessibilityLabel={`${delivery().label}, ${delivery().method}, ${ago(delivery().at, now())}`}
                        onPress={() => chosen.set(delivery())}
                      >
                        <Badge variant={delivery().tone} label={delivery().label} />
                        <Text class="text-sm text-foreground">{delivery().method}</Text>
                        <Text class="text-xs text-muted-foreground">{ago(delivery().at, now())}</Text>
                        <Text class="min-w-0 flex-1 text-right text-xs text-muted-foreground truncate">{delivery().note ?? ""}</Text>
                      </Press>
                    )}
                  </List>
                )
              }
            </If>
          }
        >
          {(delivery) => <Detail server={props.server} task={props.task.id} delivery={delivery()} />}
        </If>
      </ScrollArea>
    </Dialog>
  );
}
