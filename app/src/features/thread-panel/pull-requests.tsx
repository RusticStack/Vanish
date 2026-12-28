// The pull requests of a chat: the one it is about, and the others when asked for.
import { signal, untracked } from "nsh";
import { chatKey, type ChatRef } from "../../shell/api";
import { copyReference } from "../../shell/copy";
import { linkPullRequest, stopWatching, unlinkPullRequest, watchPullRequest } from "../../shell/pull-request-links";
import { openPullRequest, pullRequestMark, pullRequestWords } from "../../shell/PullRequestBadge";
import { Button, ContextMenu, Icon, PanelRow, type MenuEntry } from "../../ui";
import type { PanelPullRequest } from "./data";

/** What the user can change about a pull request of a chat; one that only belongs to its branch can be linked. */
function linkEntries(chat: ChatRef, { host, repository, number, url, watched }: PanelPullRequest): MenuEntry[] {
  if (host == null || repository == null) return [{ label: "Link to this thread", icon: "link", onSelect: () => void linkPullRequest(chat, url) }];
  const pull = { host, repository, number };
  return [
    watched
      ? { label: "Stop watching", icon: "eye-off", onSelect: () => void stopWatching(chat, pull) }
      : { label: "Watch", icon: "eye", onSelect: () => void watchPullRequest(chat, pull) },
    { label: "Unlink from this thread", icon: "unlink", onSelect: () => void unlinkPullRequest(chat, pull) },
  ];
}

function Line(props: { chat: ChatRef; pullRequest: PanelPullRequest }) {
  const mark = () => pullRequestMark(props.pullRequest.state);
  const name = () => `#${props.pullRequest.number}${props.pullRequest.title ? `: ${props.pullRequest.title}` : ""}`;
  const words = () => [pullRequestWords(props.pullRequest), props.pullRequest.watched && "watched by the server"].filter(Boolean).join(", ");
  return (
    <ContextMenu
      items={[
        { label: "Open pull request", icon: "arrow-up-right", onSelect: () => void openPullRequest(props.pullRequest) },
        { label: "Copy link", icon: "copy", onSelect: () => void copyReference(props.pullRequest.url, "Link") },
        "separator",
        ...linkEntries(props.chat, props.pullRequest),
      ]}
      trigger={
        <PanelRow
          leading={<Icon name={mark().icon} tone={mark().tone} size="sm" />}
          label={name()}
          accessibilityLabel={`Pull request ${name()}, ${words()}`}
          hint={`${props.pullRequest.title ?? `Pull request #${props.pullRequest.number}`}\n${words()}`}
          trailing={
            <If when={props.pullRequest.watched}>
              <Icon name="eye" size="sm" />
            </If>
          }
          onPress={() => void openPullRequest(props.pullRequest)}
        />
      }
    />
  );
}

function List(props: { chat: ChatRef; pullRequests: readonly PanelPullRequest[] }) {
  const open = signal(false);
  const others = () => props.pullRequests.slice(1);
  return (
    <>
      <Each of={props.pullRequests.slice(0, 1)} key={() => "current"}>{(item) => <Line chat={props.chat} pullRequest={item()} />}</Each>
      <If when={others().length > 0}>
        <Button
          class="self-stretch justify-start"
          size="sm"
          variant="ghost-muted"
          icon={open() ? "chevron-up" : "chevron-down"}
          label={open() ? "Show less" : `Show ${others().length} more`}
          accessibilityLabel={open() ? "Show fewer pull requests" : `Show ${others().length} more pull requests`}
          onPress={() => open.update((is) => !is)}
        />
      </If>
      <Each of={open() ? others() : []} key={(item) => item.url}>{(item) => <Line chat={props.chat} pullRequest={item()} />}</Each>
    </>
  );
}

/** Each chat starts with its others folded. */
export function PullRequests(props: { chat: ChatRef; pullRequests: readonly PanelPullRequest[] }) {
  return <Each of={[props.chat]} key={chatKey}>{(chat) => <List chat={untracked(chat)} pullRequests={props.pullRequests} />}</Each>;
}
