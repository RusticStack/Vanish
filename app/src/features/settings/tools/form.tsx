// Adding an MCP server, changing a saved one, or taking one over from an agent's own configuration.
import { signal, Text, View } from "nsh";
import type { McpClient, McpDraft, McpField, McpProblem, McpVariable } from "vanish-native";
import { toast, Button, Checkbox, cx, Dialog, Field, Input, phone, ScrollArea, Tabs } from "../../../ui";
import { errorText } from "../asked";
import { settingsData } from "../source";

const REFERENCE = "${NAME}";
const newVariable = (): McpVariable => ({ name: "", value: "", secret: true, saved: null });
const newClient = (): McpClient => ({ id: "", secret: "", secretSaved: false, issuer: "", tokenEndpoint: "" });

export const newDraft = (): McpDraft => ({ origin: "new", source: "", name: "", command: true, program: "", args: "", url: "", variables: [], client: null, dropped: [] });

function VariableRow(props: { variable: McpVariable; header: boolean; problem: McpProblem | null; onChange: (next: Partial<McpVariable>) => void; onRemove: () => void }) {
  const kept = () => Boolean(props.variable.saved) && props.variable.value === "";
  const noun = () => (props.header ? "header" : "variable");
  return (
    <View class="gap-1">
      <View class={cx("flex-row items-center gap-2", phone("flex-wrap"))}>
        <Input
          class={cx("min-w-0 flex-1", phone("min-w-36"))}
          value={props.variable.name}
          placeholder={props.header ? "Authorization" : "API_KEY"}
          accessibilityLabel={props.header ? "Header name" : "Variable name"}
          invalid={props.problem !== null}
          onChange={(name) => props.onChange({ name })}
        />
        <Input
          class={cx("min-w-0 flex-1", phone("min-w-36"))}
          value={props.variable.value}
          masked={props.variable.secret}
          placeholder={kept() ? "Saved. Type to replace it." : "Value"}
          accessibilityLabel={props.variable.name ? `Value of ${props.variable.name}` : `Value of the new ${noun()}`}
          onChange={(value) => props.onChange({ value })}
        />
        {/* A saved secret becomes plain text only once its value is typed again. */}
        <Checkbox label="Secret" checked={props.variable.secret} disabled={kept()} onChange={(secret) => props.onChange({ secret })} />
        <Button size="icon-sm" variant="ghost-destructive" icon="x" accessibilityLabel={`Remove ${props.variable.name || `the new ${noun()}`}`} hint="Remove" onPress={props.onRemove} />
      </View>
      <If when={props.problem}><Text class="text-xs text-destructive-foreground" accessibilityLiveRegion="polite">{props.problem?.text}</Text></If>
    </View>
  );
}

export interface McpFormProps {
  server: string;
  draft: McpDraft;
  onClose: () => void;
  /** After a server was added, by hand or from an agent. */
  onAdded: (name: string) => void;
}

export function McpForm(props: McpFormProps) {
  const draft = signal(props.draft);
  const tried = signal(false);
  const saving = signal(false);
  const failure = signal<string | null>(null);
  const change = (next: Partial<McpDraft>) => draft.update((now) => ({ ...now, ...next }));
  const changeClient = (next: Partial<McpClient>) => change({ client: { ...draft().client!, ...next } });
  const problem = () => (tried() ? settingsData().Mcp.problem(props.server, draft()) : null);
  const at = (field: McpField) => (problem()?.field === field ? problem()!.text : undefined);
  const saved = props.draft.origin === "saved";
  const submit = async () => {
    tried.set(true);
    if (saving() || settingsData().Mcp.problem(props.server, draft())) return;
    saving.set(true);
    failure.set(null);
    const name = draft().name.trim();
    try {
      await settingsData().Mcp.save(props.server, draft());
      toast({ type: "success", title: saved ? `Saved ${name}` : `Added ${name}` });
      props.onClose();
      if (!saved) props.onAdded(name);
    } catch (error) {
      failure.set(errorText(error));
      saving.set(false);
    }
  };
  return (
    <Dialog
      open
      size="xl"
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
      title={saved ? `Edit ${props.draft.name}` : props.draft.origin === "agent" ? `Add ${props.draft.source} to Vanish` : "Add an MCP server"}
      description={props.draft.origin === "agent" ? "Every agent gets it from Vanish. The agent's own configuration stays as it is." : "Every agent on this server gets it."}
      footer={
        <>
          <Button variant="outline" label="Cancel" onPress={props.onClose} />
          <Button label={saved ? "Save" : "Add server"} loading={saving()} onPress={() => void submit()} />
        </>
      }
    >
      <ScrollArea class="max-h-128 min-h-0 shrink" contentClass="gap-4 px-1 pb-1">
        <Field label="Name" error={at("name")}>
          <Input accessibilityLabel="Name" value={draft().name} disabled={saved} autoFocus={!saved} invalid={at("name") !== undefined} onChange={(name) => change({ name })} onSubmit={() => void submit()} />
        </Field>
        {props.draft.origin === "new" ? (
          <Tabs
            variant="segmented"
            accessibilityLabel="How Vanish reaches it"
            tabs={[{ value: "command", label: "Command" }, { value: "url", label: "URL" }]}
            value={draft().command ? "command" : "url"}
            onChange={(value) => change({ command: value === "command" })}
          />
        ) : null}
        <If
          when={draft().command}
          else={
            <Field label="URL" error={at("url")}>
              <Input accessibilityLabel="URL" placeholder="https://" value={draft().url} invalid={at("url") !== undefined} onChange={(url) => change({ url })} onSubmit={() => void submit()} />
            </Field>
          }
        >
          <View class="gap-4">
            <Field label="Command" error={at("program")}>
              <Input accessibilityLabel="Command" placeholder="npx" value={draft().program} invalid={at("program") !== undefined} onChange={(program) => change({ program })} onSubmit={() => void submit()} />
            </Field>
            <Field label="Arguments, one per line">
              <Input multiline accessibilityLabel="Arguments, one per line" value={draft().args} onChange={(args) => change({ args })} />
            </Field>
          </View>
        </If>
        <View class="gap-2">
          <View class="flex-row items-center gap-2">
            <Text class="min-w-0 flex-1 text-sm font-medium text-foreground">{draft().command ? "Environment variables" : "Headers"}</Text>
            <Button size="sm" variant="outline" icon="plus" label={draft().command ? "Add variable" : "Add header"} onPress={() => change({ variables: [...draft().variables, newVariable()] })} />
          </View>
          <Each of={draft().variables} key="index">
            {(variable, index) => (
              <VariableRow
                variable={variable()}
                header={!draft().command}
                problem={problem()?.field === "variable" && problem()!.index === index() ? problem() : null}
                onChange={(next) => change({ variables: draft().variables.map((entry, place) => (place === index() ? { ...entry, ...next } : entry)) })}
                onRemove={() => change({ variables: draft().variables.filter((_, place) => place !== index()) })}
              />
            )}
          </Each>
          <Text class="text-xs text-muted-foreground">{`Write ${REFERENCE} to read a value from the server's variables instead of saving it here.`}</Text>
        </View>
        <If when={!draft().command}>
          <View class="gap-3">
            <View class="flex-row items-center gap-3">
              <Text class="min-w-0 flex-1 text-sm font-medium text-foreground">Client registration</Text>
              <Tabs
                variant="segmented"
                accessibilityLabel="Client registration"
                tabs={[{ value: "automatic", label: "Automatic" }, { value: "manual", label: "Manual" }]}
                value={draft().client ? "manual" : "automatic"}
                onChange={(value) => change({ client: value === "manual" ? (draft().client ?? props.draft.client ?? newClient()) : null })}
              />
            </View>
            <Text class="text-xs text-muted-foreground">
              {draft().client
                ? "Use a client you registered with the server, for servers such as Google's that let no app register one."
                : "Vanish registers a client itself when the server signs in with OAuth and allows it."}
            </Text>
            <If when={draft().client}>
              {(client) => (
                <View class="gap-4">
                  <Field label="Client ID" error={at("clientId")}>
                    <Input accessibilityLabel="Client ID" value={client().id} invalid={at("clientId") !== undefined} onChange={(id) => changeClient({ id })} />
                  </Field>
                  <Field label="Client secret">
                    <Input masked accessibilityLabel="Client secret" value={client().secret} placeholder={client().secretSaved ? "Saved. Type to replace it." : "Only if the client has one"} onChange={(secret) => changeClient({ secret })} />
                  </Field>
                  <Field label="Issuer, if not the server's own" error={at("issuer")}>
                    <Input accessibilityLabel="Issuer, if not the server's own" placeholder="https://" value={client().issuer} invalid={at("issuer") !== undefined} onChange={(issuer) => changeClient({ issuer })} />
                  </Field>
                  <Field label="Token endpoint, if not on the issuer's address" error={at("tokenEndpoint")}>
                    <Input accessibilityLabel="Token endpoint, if not on the issuer's address" placeholder="https://" value={client().tokenEndpoint} invalid={at("tokenEndpoint") !== undefined} onChange={(tokenEndpoint) => changeClient({ tokenEndpoint })} />
                  </Field>
                </View>
              )}
            </If>
          </View>
        </If>
        <If when={props.draft.dropped.length > 0}><Text class="text-xs text-muted-foreground">{`Vanish does not take over these settings: ${props.draft.dropped.join(", ")}.`}</Text></If>
        <If when={failure()}><Text class="text-sm text-destructive-foreground" accessibilityLiveRegion="polite">{failure()}</Text></If>
      </ScrollArea>
    </Dialog>
  );
}
