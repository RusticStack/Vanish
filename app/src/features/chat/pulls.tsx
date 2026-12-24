// Pull requests a message links to, and the question which one belongs to the chat.
import { cleanup, signal, Text, View } from "nsh";
import { ChatPulls, PullRequestChats, type ChatPull, type ChatWatched, type FoundPullRequest } from "vanish-native";
import { findProject, findThread } from "../../shell/api";
import { copyReference } from "../../shell/copy";
import { linkedPullRequest, linkPullRequest, stopWatching, unlinkPullRequest, watchPullRequest } from "../../shell/pull-request-links";
import { Button, ContextMenu, cx, Dialog, Field, HoverCard, Icon, Input, Spinner, type IconName, type MenuEntry } from "../../ui";
import { once, type ChatView } from "./view";
import { openWeb, webMenu } from "./web";

interface PullLook {
  icon: IconName;
  tone: string;
  tint: string;
  says: string;
  word: string;
}

export const pulls: Record<ChatPull["state"], PullLook> = {
  open: { icon: "git-pull-request", tone: "text-success-foreground", tint: "tint-success-foreground", says: "Open pull request", word: "Open" },
  draft: { icon: "git-pull-request", tone: "text-muted-foreground", tint: "tint-muted-foreground", says: "Draft pull request", word: "Draft" },
  merged: { icon: "git-merge", tone: "text-info-foreground", tint: "tint-info-foreground", says: "Merged pull request", word: "Merged" },
  closed: { icon: "git-pull-request-closed", tone: "text-destructive-foreground", tint: "tint-destructive-foreground", says: "Closed pull request", word: "Closed" },
};

/** What a card says of a pull request. */
interface About {
  number: number;
  title: string;
  state: ChatPull["state"];
  head: string;
  base: string;
  author?: string | null;
}

const ofLinked = (pull: ChatWatched): About => pull;
const ofFound = (pull: FoundPullRequest): About => ({ number: pull.number, title: pull.title, state: pull.state, head: pull.from, base: pull.into });

export function PullCard(props: { pull: About }) {
  const look = () => pulls[props.pull.state];
  return (
    <View class="max-w-80 gap-1">
      <View class="flex-row items-center gap-1.5">
        <Icon name={look().icon} size="sm" class={look().tint} />
        <Text class="text-xs font-medium text-popover-foreground">{`Pull request #${props.pull.number}`}</Text>
        <Text class={cx("text-xs font-medium", look().tone)}>{look().word}</Text>
      </View>
      <Text class="text-sm text-popover-foreground">{props.pull.title}</Text>
      <View class="flex-row items-center gap-1">
        <Text class="min-w-0 shrink truncate font-mono text-2xs text-muted-foreground">{props.pull.head}</Text>
        <Icon name="arrow-right" size="xs" />
        <Text class="min-w-0 shrink truncate font-mono text-2xs text-muted-foreground">{props.pull.base}</Text>
      </View>
      <If when={props.pull.author}>{(author) => <Text class="text-xs text-muted-foreground">{`@${author()}`}</Text>}</If>
    </View>
  );
}

/** Asks GitHub about a pull request the chat does not have. */
async function find(view: ChatView, address: string): Promise<FoundPullRequest> {
  const project = view.chat ? findProject(view.chat.server, findThread(view.chat)?.projectId) : undefined;
  if (!view.chat || !project) throw new Error("This thread has no project to look it up with.");
  return PullRequestChats.find(view.chat.server, project.id, address);
}

function Fetched(props: { view: ChatView; address: string }) {
  const found = signal<FoundPullRequest | null>(null);
  const failure = signal<string | null>(null);
  find(props.view, props.address).then(found.set, (error) => failure.set(error instanceof Error ? error.message : String(error)));
  return (
    <If when={found()} else={<Text class="max-w-80 text-xs text-muted-foreground">{failure() ?? "Looking it up…"}</Text>}>
      {(found) => <PullCard pull={ofFound(found())} />}
    </If>
  );
}

/** What can be done with the pull request at an address. */
export function pullMenu(view: ChatView, address: string): MenuEntry[] {
  const chat = view.chat;
  const name = ChatPulls.name(address);
  const items: MenuEntry[] = [...webMenu(view, address), { label: "Copy link", icon: "copy", onSelect: () => void copyReference(address, "Link") }];
  if (!chat || !name) return items;
  const linked = linkedPullRequest(chat, address);
  if (!linked) return [...items, "separator", { label: "Link to this thread", icon: "link", onSelect: () => void linkPullRequest(chat, address) }];
  return [
    ...items,
    "separator",
    linked.watched
      ? { label: "Stop watching", icon: "eye-off", onSelect: () => void stopWatching(chat, name) }
      : { label: "Watch", icon: "eye", onSelect: () => void watchPullRequest(chat, name) },
    { label: "Unlink from this thread", icon: "unlink", onSelect: () => void unlinkPullRequest(chat, name) },
  ];
}

/** A link of a message to a pull request. */
export function PullLink(props: { view: ChatView; label: string; address: string }) {
  const known = () => (props.view.chat ? linkedPullRequest(props.view.chat, props.address)?.now : null);
  const look = () => (known() ? pulls[known()!.state] : null);
  return (
    <ContextMenu
      class="max-w-full"
      items={pullMenu(props.view, props.address)}
      trigger={
        <HoverCard
          placement="top"
          trigger={
            <View
              role="link"
              accessibilityLabel={`${look()?.says ?? "Pull request"}, ${props.label}`}
              class="group max-w-full flex-row items-center gap-1 rounded-sm focus-visible:ring-2 focus-visible:ring-ring"
              onPress={() => void openWeb(props.view, props.address)}
            >
              <Icon name={look()?.icon ?? "git-pull-request"} size="sm" class={look()?.tint ?? "tint-info-foreground"} />
              <Text class="min-w-0 shrink truncate text-sm leading-[17px] text-info-foreground group-hover:underline">{props.label}</Text>
            </View>
          }
        >
          <If when={known()} else={<Fetched view={props.view} address={props.address} />}>{(known) => <PullCard pull={ofLinked(known())} />}</If>
        </HoverCard>
      }
    />
  );
}

// Typing asks GitHub once it rests.
const REST = 450;

/** Links a pull request to the chat by its address or its number. */
export function LinkPullRequest(props: { view: ChatView; onClose: () => void }) {
  const chat = props.view.chat!;
  const typed = signal("");
  const address = signal<string | null>(null);
  const problem = signal<string | null>(null);
  const found = signal<FoundPullRequest | null>(null);
  const looking = signal(false);
  const linking = signal(false);
  let timer: number | null = null;
  cleanup(() => {
    if (timer !== null) clearTimeout(timer);
  });
  const look = (at: string) => {
    const mine = () => once(address) === at;
    looking.set(true);
    // What GitHub does not tell can still be linked.
    find(props.view, at)
      .then((pull) => mine() && found.set(pull), () => {})
      .finally(() => mine() && looking.set(false));
  };
  const type = (text: string) => {
    typed.set(text);
    if (timer !== null) clearTimeout(timer);
    found.set(null);
    looking.set(false);
    problem.set(null);
    address.set(null);
    try {
      address.set(ChatPulls.address(chat.server, chat.thread, text));
    } catch (error) {
      problem.set(error instanceof Error ? error.message : String(error));
      return;
    }
    const at = once(address);
    if (at !== null) timer = setTimeout(() => look(at), REST);
    else if (text.trim() !== "") problem.set("Use the address of a pull request, 123, or #123.");
  };
  const link = async () => {
    const at = once(address);
    if (at === null || once(linking)) return;
    linking.set(true);
    const done = await linkPullRequest(chat, at);
    linking.set(false);
    if (done) props.onClose();
  };
  return (
    <Dialog
      open
      size="md"
      title="Link pull request"
      description="The thread shows how it stands, and its agent knows about it."
      dismissible={!linking()}
      onOpenChange={(open) => !open && props.onClose()}
      footer={
        <>
          <Button variant="outline" label="Cancel" disabled={linking()} onPress={() => props.onClose()} />
          <Button label="Link" loading={linking()} disabled={address() === null || linking()} onPress={() => void link()} />
        </>
      }
    >
      <Field label="Pull request" error={problem() ?? undefined}>
        <Input accessibilityLabel="Pull request" autoFocus placeholder="Address, or #42" value={typed()} onChange={type} onSubmit={() => void link()} />
      </Field>
      <View class="min-h-15 justify-center">
        <If when={looking()}><Spinner size="sm" tone="muted" label="Looking it up" /></If>
        <If when={found()}>{(found) => <PullCard pull={ofFound(found())} />}</If>
      </View>
    </Dialog>
  );
}
