// What went wrong and what was slow on a server, from the logs it writes.
import { Text, View } from "nsh";
import type { LogReport } from "vanish-native";
import { attempt } from "../../../shell/api";
import { Badge, Button, SettingsGroup } from "../../../ui";
import { useNow } from "../accounts/parts";
import { ago } from "../accounts/words";
import { ask } from "../asked";
import { FailedRow, LoadingRows } from "../servers";
import { settingsData } from "../source";
import { Facts, Heads, Line, LongText, None, TraceId, type Col } from "./table";
import { spanText } from "./words";

const failures: readonly Col[] = [{ title: "Step", width: "w-56" }, { title: "Cause" }, { title: "Took", width: "w-16", end: true }, { title: "Ended", width: "w-18", end: true }];
const common: readonly Col[] = [{ title: "Step", width: "w-56" }, { title: "Cause" }, { title: "Times", width: "w-14", end: true }, { title: "Last", width: "w-18", end: true }];
const slow: readonly Col[] = [{ title: "Step" }, { title: "Took", width: "w-16", end: true }, { title: "Ended", width: "w-18", end: true }, { title: "Trace", width: "w-48" }];
const lines: readonly Col[] = [{ title: "Time", width: "w-18" }, { title: "Level", width: "w-18" }, { title: "Step", width: "w-44" }, { title: "Message" }, { title: "Trace", width: "w-32" }];
const names: readonly Col[] = [{ title: "Step" }, { title: "Times", width: "w-16", end: true }, { title: "Failed", width: "w-16", end: true }, { title: "Average", width: "w-18", end: true }, { title: "Longest", width: "w-18", end: true }];

const count = (value: number) => value.toLocaleString("en-US");
const strong = (text: string) => <Text class="text-xs font-medium text-foreground truncate">{text}</Text>;

function Tables(props: { report: LogReport }) {
  const now = useNow();
  const { report } = props;
  return (
    <>
      <SettingsGroup title="Newest failures">
        {report.failures.length === 0 ? <None>Nothing failed.</None> : <Heads cols={failures} />}
        {report.failures.map((entry) => (
          <Line cols={failures} label={entry.name} cells={[strong(entry.name), <LongText text={entry.cause} />, spanText(entry.ms), () => ago(entry.at, now())]} />
        ))}
      </SettingsGroup>
      <SettingsGroup title="Most common failures">
        {report.common.length === 0 ? <None>Nothing failed more than once.</None> : <Heads cols={common} />}
        {report.common.map((entry) => (
          <Line cols={common} label={entry.name} cells={[strong(entry.name), <LongText text={entry.cause} />, count(entry.count), () => ago(entry.at, now())]} />
        ))}
      </SettingsGroup>
      <SettingsGroup title="Warnings and errors">
        {report.lines.length === 0 ? <None>No warnings and no errors.</None> : <Heads cols={lines} />}
        {report.lines.map((entry) => (
          <Line
            cols={lines}
            label={`${entry.level}: ${entry.span}`}
            cells={[() => ago(entry.at, now()), <Badge variant={/error|fatal/i.test(entry.level) ? "error" : "warning"} label={entry.level} />, strong(entry.span), <LongText text={entry.text} mono />, <TraceId id={entry.trace} />]}
          />
        ))}
      </SettingsGroup>
      <SettingsGroup title="Slowest steps">
        {report.slowest.length === 0 ? <None>Nothing was recorded.</None> : <Heads cols={slow} />}
        {report.slowest.map((entry) => (
          <Line cols={slow} label={entry.name} cells={[strong(entry.name), spanText(entry.ms), () => ago(entry.at, now()), <TraceId id={entry.trace} />]} />
        ))}
      </SettingsGroup>
      <SettingsGroup title="Most frequent steps">
        {report.names.length === 0 ? <None>Nothing was recorded.</None> : <Heads cols={names} />}
        {report.names.map((entry) => (
          <Line cols={names} label={entry.name} cells={[strong(entry.name), count(entry.count), count(entry.failures), spanText(entry.average), spanText(entry.longest)]} />
        ))}
      </SettingsGroup>
    </>
  );
}

export function Logs(props: { server: string }) {
  const now = useNow();
  const report = ask(() => settingsData().ServerDiagnostics.logs(props.server));
  return (
    <>
      <SettingsGroup
        title="Logs"
        description={report.value() ? `Every step the server takes is written down. Read ${ago(report.value()!.at, now())}.` : "Every step the server takes is written down."}
        actions={
          <View class="flex-row items-center gap-1.5">
            <Button size="sm" variant="outline" icon="folder-open" label="Open logs folder" onPress={() => void attempt("Could not open the folder", settingsData().ServerDiagnostics.openLogs(props.server))} />
            <Button size="icon-sm" variant="ghost-muted" icon="refresh-cw" loading={report.busy()} accessibilityLabel="Read the logs again" hint="Refresh" onPress={() => void report.again()} />
          </View>
        }
      >
        <If when={report.value()} else={report.error() ? <FailedRow title="Could not read the logs" error={report.error()!} onRetry={() => void report.again()} /> : <LoadingRows rows={2} />}>
          {(shown) => (
            <View>
              <Facts
                facts={[
                  { label: "Steps", value: () => count(shown().spans) },
                  { label: "Failed", value: () => count(shown().failed), tone: () => (shown().failed > 0 ? "danger" : null) },
                  { label: `Slower than ${spanText(shown().slowFrom)}`, value: () => count(shown().slow), tone: () => (shown().slow > 0 ? "warning" : null) },
                  { label: "Unreadable lines", value: () => count(shown().unreadable), tone: () => (shown().unreadable > 0 ? "warning" : null) },
                ]}
              />
              {report.error() ?? shown().note ? <Text class="px-4 py-2 text-xs text-warning-foreground">{report.error() ?? shown().note}</Text> : null}
            </View>
          )}
        </If>
      </SettingsGroup>
      {/* A report is replaced as a whole, so its tables are built anew. */}
      <Each of={report.value() ? [report.value()!] : []} key={(entry) => entry.at}>
        {(entry) => <Tables report={entry()} />}
      </Each>
    </>
  );
}
