// The card beside a thread the pointer rests on: where it runs, with what, and what is wrong.
import { Text, View } from "nsh";
import { PullRequestBadge, type ChatRef } from "../../shell/api";
import { Icon, ProviderIcon, type IconName } from "../../ui";
import { sidebarData } from "./data";
import { machines } from "./machines";
import { ProjectBadge } from "./project-badge";
import { runningTerminals, terminalWords } from "./terminals";

function Fact(props: { icon: IconName; text: string }) {
  return (
    <View class="flex-row items-center gap-2">
      <Icon name={props.icon} size="sm" />
      <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">{props.text}</Text>
    </View>
  );
}

export function ThreadDetails(props: { chat: ChatRef }) {
  const details = () => sidebarData().details(props.chat);
  return (
    <If when={details()}>
      {(shown) => (
        <View class="w-72 gap-2">
          <Text class="text-sm font-medium text-foreground">{shown().title}</Text>
          <If when={shown().problem}>
            <View class="flex-row items-center gap-2">
              <Icon name="circle-alert" size="sm" tone={shown().problem === "limit" ? "warning" : "destructive"} />
              <Text class={shown().problem === "limit" ? "text-xs text-warning-foreground" : "text-xs text-destructive-foreground"}>
                {shown().problem === "limit" ? "Usage limit reached" : "Error occurred"}
              </Text>
            </View>
          </If>
          <If when={machines().note(props.chat)}>
            {(note) => (
              <View class="flex-row items-center gap-2">
                <Icon name="triangle-alert" size="sm" tone="warning" />
                <Text class="min-w-0 flex-1 text-xs text-warning-foreground">{note()}</Text>
              </View>
            )}
          </If>
          <If when={shown().projectTitle}>
            <View class="flex-row items-center gap-2">
              <ProjectBadge project={shown().project} title={shown().projectTitle!} />
              <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">{shown().projectTitle}</Text>
            </View>
          </If>
          <Fact icon={shown().thisMachine ? "laptop" : "server"} text={shown().server} />
          <If when={shown().branch}><Fact icon="git-branch" text={shown().branch!} /></If>
          <If when={shown().worktree}><Fact icon="folder-git-2" text={shown().worktree!} /></If>
          <If when={shown().provider}>
            <View class="flex-row items-center gap-2">
              <ProviderIcon provider={shown().provider!} size="sm" />
              <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">{[shown().model, shown().account].filter(Boolean).join(" · ")}</Text>
            </View>
          </If>
          <If when={shown().earlier.length > 0}><Fact icon="arrow-right-left" text={`Handed off from ${shown().earlier.join(", ")}`} /></If>
          <If when={runningTerminals(props.chat)}>{(terminals) => <Fact icon="square-terminal" text={terminalWords(terminals().length)} />}</If>
          <View class="flex-row flex-wrap gap-1">
            <Each of={shown().pullRequests} key={(pull) => pull.url}>
              {(pull) => <PullRequestBadge pullRequest={{ number: pull().number, url: pull().url, state: pull().state ?? "open", checks: pull().checks }} />}
            </Each>
          </View>
        </View>
      )}
    </If>
  );
}
