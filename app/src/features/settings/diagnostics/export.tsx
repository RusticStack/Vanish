// Sending a server's own traces, metrics and logs to a collector of yours.
import { computed, signal, Text, View } from "nsh";
import type { ExportAddress, ExportCheck, ExportSignal } from "vanish-native";
import { Button, cx, Input, SettingsGroup } from "../../../ui";
import { ask, errorText } from "../asked";
import { FailedRow, LoadingRows } from "../servers";
import { settingsData } from "../source";

const signals: readonly { signal: ExportSignal; label: string }[] = [
  { signal: "traces", label: "Traces" },
  { signal: "metrics", label: "Metrics" },
  { signal: "logs", label: "Logs" },
];

const isAddress = (text: string) => /^https?:\/\/./i.test(text);

function Address(props: { server: string; label: string; address: ExportAddress; value: string; onChange: (value: string) => void }) {
  const check = signal<{ of: string; result: ExportCheck | null } | null>(null);
  /** The address that counts: what fixes it, or what the field says. */
  const target = () => (props.address.fixedBy ? props.address.running : props.value.trim());
  const shown = () => (check()?.of === target() ? check() : null);
  const test = async () => {
    const of = target();
    check.set({ of, result: null });
    const result = await settingsData()
      .ServerDiagnostics.checkExport(props.server, props.address.signal, of)
      .catch((error: unknown) => ({ ok: false, text: errorText(error) }));
    if (check()?.of === of) check.set({ of, result });
  };
  const bad = () => props.value.trim() !== "" && !isAddress(props.value.trim());
  return (
    <View class="gap-1.5">
      <View class="flex-row items-center gap-3">
        <Text class="min-w-0 flex-1 text-sm font-medium text-foreground">{props.label}</Text>
        <Text class={cx("text-xs", shown()?.result ? (shown()!.result!.ok ? "text-success-foreground" : "text-destructive-foreground") : "text-muted-foreground")} accessibilityLiveRegion="polite">
          {target() === "" ? "Off" : shown() ? (shown()!.result?.text ?? "Checking…") : "Not checked"}
        </Text>
      </View>
      <View class="flex-row items-center gap-2">
        <Input class="min-w-0 flex-1" accessibilityLabel={`Address for ${props.label.toLowerCase()}`} placeholder={`http://localhost:4318/v1/${props.address.signal}`} value={props.value} invalid={bad()} onChange={props.onChange} />
        <Button variant="outline" label="Test" accessibilityLabel={`Test the address for ${props.label.toLowerCase()}`} disabled={!isAddress(target())} loading={shown() !== null && shown()!.result === null} onPress={() => void test()} />
      </View>
      {bad() ? <Text class="text-xs text-destructive-foreground">Enter an http:// or https:// address, or leave it empty to send nothing.</Text> : null}
      {props.address.fixedBy ? (
        <Text class="text-xs text-muted-foreground">{`Now: ${props.address.running || "off"}, set by ${props.address.fixedBy}. That goes before this field.`}</Text>
      ) : props.address.saved !== props.address.running ? (
        <Text class="text-xs text-muted-foreground">{`Now: ${props.address.running || "off"}. The saved address applies after a restart of the server.`}</Text>
      ) : null}
    </View>
  );
}

export function TelemetryExport(props: { server: string }) {
  const data = settingsData().ServerDiagnostics;
  const saved = ask(() => data.exports(props.server));
  const typed = signal<Partial<Record<ExportSignal, string>>>({});
  const saving = signal(false);
  const note = signal<{ text: string; failed: boolean } | null>(null);
  const savedAt = (name: ExportSignal) => saved.value()?.find((entry) => entry.signal === name)?.saved ?? "";
  const valueAt = (name: ExportSignal) => typed()[name] ?? savedAt(name);
  const changed = computed(() => signals.some(({ signal: name }) => valueAt(name).trim() !== savedAt(name)));
  const valid = () => signals.every(({ signal: name }) => valueAt(name).trim() === "" || isAddress(valueAt(name).trim()));
  const save = async () => {
    saving.set(true);
    note.set(null);
    try {
      await data.saveExports(props.server, { traces: valueAt("traces").trim(), metrics: valueAt("metrics").trim(), logs: valueAt("logs").trim() });
      await saved.again();
      typed.set({});
      note.set({ text: "Saved. Restart the server to apply it.", failed: false });
    } catch (error) {
      note.set({ text: `Not saved: ${errorText(error)}`, failed: true });
    }
    saving.set(false);
  };
  return (
    <SettingsGroup title="OpenTelemetry export" description="Send the traces, metrics and logs of this server to a collector of your own. Nothing is sent while the fields are empty.">
      <If when={saved.value()} else={saved.error() ? <FailedRow title="Could not read the addresses" error={saved.error()!} onRetry={() => void saved.again()} /> : <LoadingRows rows={3} />}>
        {(addresses) => (
          <View class="gap-4 p-4">
            {signals.map(({ signal: name, label }) => (
              <If when={addresses().find((entry) => entry.signal === name)}>
                {(address) => (
                  <Address
                    server={props.server}
                    label={label}
                    address={address()}
                    value={valueAt(name)}
                    onChange={(value) => {
                      typed.set({ ...typed(), [name]: value });
                      note.set(null);
                    }}
                  />
                )}
              </If>
            ))}
            <View class="flex-row items-center gap-2">
              <Text class={cx("min-w-0 flex-1 text-xs", note()?.failed ? "text-destructive-foreground" : "text-muted-foreground")} accessibilityLiveRegion="polite">{note()?.text ?? ""}</Text>
              <Button variant="outline" label="Discard" disabled={!changed() || saving()} onPress={() => typed.set({})} />
              <Button label="Save" disabled={!changed() || !valid()} loading={saving()} onPress={() => void save()} />
            </View>
          </View>
        )}
      </If>
    </SettingsGroup>
  );
}
