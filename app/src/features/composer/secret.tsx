import { batch, openUrl, signal, Text, View } from "nsh";
import { Button, Icon, Input, tooltip } from "../../ui";
import { RequestFrame, type RequestCardProps } from "./request-frame";
import { answerOnce } from "./state";

const host = (url: string) => /^https?:\/\/([^/?#]+)/.exec(url)?.[1] ?? url;

/** A password or key the agent needs. It goes to the server and is kept nowhere here. */
export function SecretCard(props: RequestCardProps) {
  const secret = () => props.request.secret!;
  const values = signal<Record<string, string>>({});
  const shown = signal<string | null>(null);
  const value = (name: string) => values()[name] ?? "";
  const ready = () => !props.disabled && secret().fields.every((field) => field.optional || value(field.name).trim() !== "");
  const save = async () => {
    if (!ready()) return;
    const typed = values();
    const filled: Record<string, string> = {};
    for (const [name, text] of Object.entries(typed)) if (text.trim()) filled[name] = text.trim();
    // Out of the fields while it travels, back only when it did not arrive.
    batch(() => {
      values.set({});
      shown.set(null);
    });
    if (!(await answerOnce(props.state, props.request, () => props.data.answerSecret(props.request, filled)))) values.set(typed);
  };
  const decline = () => void answerOnce(props.state, props.request, () => props.data.answerSecret(props.request, null));
  return (
    <RequestFrame
      icon="key-round"
      title={secret().label}
      onFold={props.onFold}
      note={secret().toFile ? "The agent's commands can read it for 24 hours" : "The agent never sees it"}
      problem={props.request.problem ?? props.state.failures().get(props.request.id)}
      footer={
        <>
          <Button size="sm" label="Save securely" disabled={!ready()} onPress={() => void save()} />
          <Button size="sm" variant="outline" label="Decline" disabled={props.disabled} onPress={decline} />
          <If when={secret().url}>
            {(url) => (
              <View tooltip={tooltip(url())}>
                <Button size="sm" variant="ghost-muted" trailingIcon="arrow-up-right" label={host(url())} accessibilityLabel={`Open ${host(url())}`} onPress={() => void openUrl(url())} />
              </View>
            )}
          </If>
        </>
      }
    >
      <Text class="text-sm text-foreground">{secret().reason}</Text>
      <Each of={secret().fields} key={(field) => field.name}>
        {(field) => (
          <View class="gap-1">
            <If when={secret().fields.length > 1}><Text class="text-xs font-medium text-muted-foreground">{field().optional ? `${field().label} (optional)` : field().label}</Text></If>
            <Input
              accessibilityLabel={field().label}
              placeholder={field().placeholder ?? "Paste the secret"}
              masked={field().secret && shown() !== field().name}
              disabled={props.disabled}
              value={value(field().name)}
              onChange={(text) => values.update((all) => ({ ...all, [field().name]: text }))}
              onSubmit={() => void save()}
              trailing={
                field().secret ? (
                  <Button
                    variant="ghost-muted"
                    size="icon-xs"
                    icon={shown() === field().name ? "eye-off" : "eye"}
                    accessibilityLabel={shown() === field().name ? `Hide ${field().label}` : `Show ${field().label}`}
                    onPress={() => shown.update((name) => (name === field().name ? null : field().name))}
                  />
                ) : undefined
              }
            />
          </View>
        )}
      </Each>
      <View class="flex-row items-center gap-1.5">
        <Icon name="shield-check" size="sm" tone="success" />
        <Text class="min-w-0 flex-1 text-xs text-muted-foreground">
          {secret().toFile ? "Kept out of the chat, in a private file on the server." : "Stored on the server, never shown to the agent."}
        </Text>
      </View>
    </RequestFrame>
  );
}
