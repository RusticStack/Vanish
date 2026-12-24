// What the processes of a server used over the last minutes.
import { signal, Text, View } from "nsh";
import type { UseBucket } from "vanish-native";
import { Button, SettingsGroup, Tabs, tooltip } from "../../../ui";
import { useNow } from "../accounts/parts";
import { ago } from "../accounts/words";
import { ask } from "../asked";
import { bytesText } from "../bytes";
import { Unanswered } from "../servers";
import { settingsData } from "../source";
import { Heads, Line, None, Wide, type Col } from "./table";
import { percent, spanText } from "./words";

const periods = [5, 15, 30, 60].map((minutes) => ({ value: String(minutes), label: minutes === 60 ? "1 h" : `${minutes} min` }));

const cols: readonly Col[] = [
  { title: "Process" },
  { title: "Kind", width: "w-24" },
  { title: "CPU time", width: "w-18", end: true },
  { title: "Peak CPU", width: "w-16", end: true },
  { title: "Peak memory", width: "w-22", end: true },
  { title: "Read", width: "w-18", end: true },
  { title: "Written", width: "w-18", end: true },
  { title: "PID", width: "w-14", end: true },
];

interface Series {
  name: string;
  color: string;
  of: (bucket: UseBucket) => number;
}

function Bars(props: { title: string; most: string; buckets: readonly UseBucket[]; series: readonly Series[]; label: (bucket: UseBucket) => string }) {
  const top = () => Math.max(1, ...props.buckets.flatMap((bucket) => props.series.map((series) => series.of(bucket))));
  return (
    <View class="min-w-64 flex-1 gap-2 p-4" role="image" accessibilityLabel={`${props.title}. ${props.most}`}>
      <View class="flex-row items-center gap-3">
        <Text class="min-w-0 flex-1 text-xs font-medium text-foreground">{props.title}</Text>
        {props.series.map((series) => (
          <View class="flex-row items-center gap-1">
            <View class={`size-2 rounded-sm ${series.color}`} />
            <Text class="text-xs text-muted-foreground">{series.name}</Text>
          </View>
        ))}
      </View>
      <View class="h-24 flex-row items-end gap-0.5">
        <Each of={props.buckets} key={(bucket) => bucket.at}>
          {(bucket) => (
            <View class="h-full min-w-0 flex-1 flex-row items-end gap-px rounded-sm hover:bg-muted" tooltip={tooltip(props.label(bucket()), undefined, "top")}>
              {props.series.map((series) => (
                <View class={`min-w-0 flex-1 rounded-t-sm ${series.color}`} style={{ height: `${series.of(bucket()) === 0 ? 0 : Math.max(2, (series.of(bucket()) / top()) * 100)}%` }} />
              ))}
            </View>
          )}
        </Each>
      </View>
      <Text class="text-xs text-muted-foreground">{props.most}</Text>
    </View>
  );
}

const clock = (at: number) => {
  const date = new Date(at);
  return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;
};

export function History(props: { server: string }) {
  const minutes = signal("15");
  const now = useNow();
  const history = ask(() => settingsData().ServerDiagnostics.history(props.server, Number(minutes())));
  const most = (of: (bucket: UseBucket) => number) => Math.max(0, ...(history.value()?.buckets.map(of) ?? []));
  return (
    <SettingsGroup
      title="Resource history"
      description={history.value() ? `Checked ${ago(history.value()!.at, now())}. The server keeps it until it restarts.` : "The server keeps it until it restarts."}
      actions={
        <View class="flex-row items-center gap-1.5">
          <Tabs variant="segmented" accessibilityLabel="Period" tabs={periods} value={minutes()} onChange={minutes.set} />
          <Button size="icon-sm" variant="ghost-muted" icon="refresh-cw" loading={history.busy()} accessibilityLabel="Refresh the resource history" hint="Refresh" onPress={() => void history.again()} />
        </View>
      }
    >
      <If
        when={history.value()}
        else={<Unanswered title="Could not read the resource history" error={history.error()} rows={3} onRetry={() => void history.again()} />}
      >
        {(shown) => (
          <View>
            <If when={shown().error || history.error()}><Text class="border-b border-border px-4 py-2 text-xs text-warning-foreground">{history.error() ?? shown().error}</Text></If>
            <If
              when={shown().buckets.length === 0}
              else={
                <View class="flex-row flex-wrap border-b border-border">
                  <Bars
                    title="CPU"
                    most={`Highest: ${percent(most((bucket) => bucket.peak))}`}
                    buckets={shown().buckets}
                    series={[{ name: "Average", color: "bg-info", of: (bucket) => bucket.cpu }, { name: "Peak", color: "bg-info/40", of: (bucket) => bucket.peak }]}
                    label={(bucket) => `${clock(bucket.at)}: ${percent(bucket.cpu)} on average, ${percent(bucket.peak)} at most`}
                  />
                  <Bars
                    title="Reads and writes"
                    most={`Highest: ${bytesText(most((bucket) => Math.max(bucket.read, bucket.write)))}`}
                    buckets={shown().buckets}
                    series={[{ name: "Read", color: "bg-success", of: (bucket) => bucket.read }, { name: "Written", color: "bg-warning", of: (bucket) => bucket.write }]}
                    label={(bucket) => `${clock(bucket.at)}: ${bytesText(bucket.read)} read, ${bytesText(bucket.write)} written`}
                  />
                </View>
              }
            >
              <None>Nothing was measured in this time yet.</None>
            </If>
            <If when={shown().rows.length > 0}>
              <Wide>
                <Heads cols={cols} />
                <Each of={shown().rows} key={(row) => row.key}>
                  {(row) => (
                    <Line
                      cols={cols}
                      label={row().name}
                      cells={[
                        <Text class="text-xs font-medium text-foreground truncate" tooltip={tooltip(row().command)}>{row().name}</Text>,
                        () => row().kind,
                        () => spanText(row().cpuSeconds * 1000),
                        () => percent(row().peakCpu),
                        () => bytesText(row().peakMemory),
                        () => bytesText(row().read),
                        () => bytesText(row().write),
                        () => String(row().pid),
                      ]}
                    />
                  )}
                </Each>
              </Wide>
            </If>
          </View>
        )}
      </If>
    </SettingsGroup>
  );
}