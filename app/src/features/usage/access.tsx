// Asks which accounts Vanish may show the usage of, before it reads their files.
import { signal, Text, View } from "nsh";
import { attempt } from "../../shell/api";
import { Button, ProviderIcon, Switch } from "../../ui";
import { usage, type UsageAccess } from "./data";

const keyOf = (request: UsageAccess) => `${request.server}\n${request.instance}`;

/** The page's content until every account has an answer. */
export function AccessQuestion(props: { requests: readonly UsageAccess[] }) {
  const left = signal<ReadonlySet<string>>(new Set());
  const saving = signal(false);
  const several = () => new Set(props.requests.map((request) => request.server)).size > 1;
  const none = () => props.requests.every((request) => left().has(keyOf(request)));
  const reads = (request: UsageAccess) => [several() ? request.serverName : null, request.paths.length > 0 ? `Session files in ${request.paths.join(", ")}` : "Session files"].filter(Boolean).join(" · ");
  const pick = (request: UsageAccess, picked: boolean) =>
    left.update((known) => {
      const next = new Set(known);
      if (picked) next.delete(keyOf(request));
      else next.add(keyOf(request));
      return next;
    });
  const answer = async (allow: boolean) => {
    saving.set(true);
    await attempt("Could not save usage access", Promise.all(props.requests.map((request) => usage.allow(request.server, request.instance, allow && !left().has(keyOf(request))))));
    saving.set(false);
  };
  return (
    <View class="mx-auto w-full max-w-112 gap-5 pt-24">
      <View class="gap-1">
        <Text class="text-xl font-semibold text-foreground" role="header">
          Show agent usage?
        </Text>
        <Text class="text-sm text-muted-foreground">Vanish reads these from each agent, system-wide. Pick which agents to allow.</Text>
      </View>
      <View class="overflow-hidden rounded-2xl border border-border bg-card">
        <Each of={props.requests} key={keyOf}>
          {(request, index) => (
            <View class={index() > 0 ? "flex-row items-center gap-3 border-t border-border px-3.5 py-3" : "flex-row items-center gap-3 px-3.5 py-3"}>
              <ProviderIcon provider={request().provider} />
              <View class="min-w-0 flex-1 gap-0.5">
                <Text class="text-sm font-medium text-foreground">{request().name}</Text>
                <Text class="text-xs text-muted-foreground">{reads(request())}</Text>
              </View>
              <Switch checked={!left().has(keyOf(request()))} disabled={saving()} accessibilityLabel={request().name} onChange={(picked) => pick(request(), picked)} />
            </View>
          )}
        </Each>
      </View>
      <View class="flex-row justify-end gap-2">
        <Button variant="outline" label="Don't allow" disabled={saving()} onPress={() => void answer(false)} />
        <Button label="Allow" disabled={saving() || none()} onPress={() => void answer(true)} />
      </View>
    </View>
  );
}
