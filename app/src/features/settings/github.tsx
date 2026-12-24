// Whether the server can use GitHub: through the user's own `gh`, which holds the sign-in.
import { Text, View } from "nsh";
import type { GitHubState } from "vanish-native";
import { Button, CodeBlock, Icon, SettingsRow } from "../../ui";
import { ask } from "./asked";
import { EachServer, Unanswered } from "./servers";
import { settingsData } from "./source";

function words(state: GitHubState): { title: string; text: string; ok: boolean; command?: string } {
  if (!state.installed) {
    return {
      ok: false,
      title: "The GitHub CLI is not installed",
      text: `Vanish uses it for pull requests. ${state.hint ?? "Install it on the server."} Then check again.`,
    };
  }
  if (state.signedIn === "no") {
    return { ok: false, title: "Not signed in to GitHub", text: "Run this in a terminal on the server, then check again.", command: "gh auth login" };
  }
  if (state.signedIn === "unknown") {
    return { ok: false, title: "Could not check the GitHub sign-in", text: state.detail ?? "The GitHub CLI did not say whether it is signed in." };
  }
  return { ok: true, title: state.account ? `Signed in as ${state.account}` : "Signed in to GitHub", text: "Pull requests are read and created with the GitHub CLI. Vanish never sees the sign-in." };
}

function GitHubRow(props: { server: string }) {
  const asked = ask(() => settingsData().GitHub.check(props.server));
  const check = () => (
    <Button variant="outline" size="sm" icon="refresh-cw" label={asked.busy() ? "Checking…" : "Check again"} loading={asked.busy()} onPress={() => void asked.again()} />
  );
  return (
    <If when={asked.value()} else={<Unanswered title="Could not check GitHub" error={asked.error()} onRetry={() => void asked.again()} />}>
      {(state) => (
        <View>
          <If when={state().gitMissing}>
            {(hint) => <SettingsRow title="Git is not installed" mark={<Icon name="triangle-alert" size="sm" tone="warning" />} description={`Vanish needs it for branches, changes and worktrees. ${hint()} Then check again.`} />}
          </If>
          <SettingsRow
            title={words(state()).title}
            mark={<Icon name={words(state()).ok ? "circle-check" : "triangle-alert"} size="sm" tone={words(state()).ok ? "success" : "warning"} />}
            description={words(state()).text}
            note={
              <View class="flex-row flex-wrap gap-x-3">
                <If when={state().version}><Text class="text-xs text-muted-foreground">{`GitHub CLI ${state().version}`}</Text></If>
                <If when={state().host && state().host !== "github.com"}><Text class="text-xs text-muted-foreground">{state().host}</Text></If>
                <If when={asked.error()}><Text class="text-xs text-destructive-foreground">{`Could not check again: ${asked.error()}`}</Text></If>
              </View>
            }
            below={words(state()).command ? <CodeBlock language="shell" title="Terminal" code={words(state()).command!} /> : null}
          >
            {check()}
          </SettingsRow>
        </View>
      )}
    </If>
  );
}

export const GitHubSection = () => <EachServer title="GitHub">{(server) => <GitHubRow server={server} />}</EachServer>;