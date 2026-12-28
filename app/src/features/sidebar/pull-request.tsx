// A new chat on a pull request: name it, see which one it is, choose where it is checked out.
import { signal, Text, untracked, View } from "nsh";
import { Live, PullRequestChats, type FoundPullRequest } from "vanish-native";
import { client, currentChat, findProject, findThread, registerCommands, route, type Project } from "../../shell/api";
import { setWorkspaceChoice } from "../../shell/git";
import { Button, cx, Dialog, Field, Input, Spinner, toast } from "../../ui";
import { startThread } from "./actions";
import { fixturePullRequests } from "./add-fixture";

export type PullRequestSource = Pick<typeof PullRequestChats, "reference" | "find" | "checkOut">;
let data: PullRequestSource | null = null;
const requests = () => (data ??= Live.fixtures() ? fixturePullRequests() : PullRequestChats);

const states = {
  open: { word: "Open", ink: "text-success-foreground" },
  draft: { word: "Draft", ink: "text-muted-foreground" },
  merged: { word: "Merged", ink: "text-info-foreground" },
  closed: { word: "Closed", ink: "text-muted-foreground" },
};
const reason = (error: unknown) => (error instanceof Error ? error.message : String(error));
// Look up the pull request once typing stops.
const REST = 450;

interface Asked {
  project: Project;
  /** Typed in and looked up at once. */
  reference?: string;
  /** Sets up the new chat before it is on screen. */
  onStarted?: (project: { server: string; projectId: string }) => void;
}

function Form(props: Asked & { onClose: () => void }) {
  const { server, id, title } = untracked(() => props.project);
  const typed = signal("");
  const found = signal<FoundPullRequest | null>(null);
  const looking = signal(false);
  const problem = signal<string | null>(null);
  /** Where it is being checked out. */
  const making = signal<"local" | "worktree" | null>(null);
  let asked = 0;
  let timer: number | null = null;

  const look = async (reference: string) => {
    const turn = asked;
    try {
      const request = await requests().find(server, id, reference);
      if (turn === asked) found.set(request);
    } catch (error) {
      if (turn === asked) problem.set(reason(error));
    }
    if (turn === asked) looking.set(false);
  };
  const type = (text: string) => {
    typed.set(text);
    asked += 1;
    found.set(null);
    problem.set(null);
    if (timer !== null) clearTimeout(timer);
    const reference = requests().reference(text);
    looking.set(reference !== null);
    if (reference !== null) timer = setTimeout(() => void look(reference), REST);
    else if (text.trim() !== "") problem.set("Use the address of a pull request, 123, or #123.");
  };
  const given = untracked(() => props.reference);
  if (given) type(given);
  const start = async (mode: "local" | "worktree") => {
    const reference = requests().reference(untracked(typed));
    if (!untracked(found) || !reference || untracked(making)) return;
    making.set(mode);
    problem.set(null);
    try {
      const made = await requests().checkOut(server, id, reference, mode === "worktree");
      if (!made.upToDate) {
        toast({
          type: "warning",
          title: "Checked out, but maybe not the latest commit",
          description: "The code may differ from the pull request. Local commits or changes keep a checkout where it is.",
        });
      }
      props.onClose();
      startThread(server, id, () => {
        setWorkspaceChoice(server, id, { mode: "local", branch: made.branch, worktreePath: made.worktreePath ?? null, startFromOrigin: false });
        props.onStarted?.({ server, projectId: id });
      });
    } catch (error) {
      problem.set(reason(error));
      making.set(null);
    }
  };
  const blocked = () => found() === null || making() !== null;

  return (
    <Dialog
      open
      title="New thread from pull request"
      description={`Checks out a pull request of ${title} and starts a thread on its branch.`}
      dismissible={making() === null}
      onOpenChange={(open) => !open && props.onClose()}
      footer={
        <>
          <Button variant="outline" label="Cancel" disabled={making() !== null} onPress={() => props.onClose()} />
          <Button variant="outline" label="In the project folder" loading={making() === "local"} disabled={blocked()} onPress={() => void start("local")} />
          <Button label="In a new worktree" loading={making() === "worktree"} disabled={blocked()} onPress={() => void start("worktree")} />
        </>
      }
    >
      <Field label="Pull request" error={problem() ?? undefined}>
        <Input accessibilityLabel="Pull request" autoFocus placeholder="Address, or #42" value={typed()} onChange={type} onSubmit={() => void start("worktree")} />
      </Field>
      <View class="min-h-15 justify-center">
        <If when={looking()}><Spinner size="sm" tone="muted" label="Looking it up" /></If>
        <If when={found()}>
          {(request) => (
            <View class="flex-row items-start gap-3 rounded-xl border border-border bg-muted/24 p-3" accessible accessibilityLabel={`#${request().number}, ${request().title}, ${states[request().state].word}`}>
              <View class="min-w-0 flex-1 gap-0.5">
                <Text class="truncate text-sm font-medium text-foreground">{request().title}</Text>
                <Text class="truncate text-xs text-muted-foreground">{`#${request().number} · ${request().from} into ${request().into}`}</Text>
              </View>
              <Text class={cx("shrink-0 text-xs", states[request().state].ink)}>{states[request().state].word}</Text>
            </View>
          )}
        </If>
      </View>
    </Dialog>
  );
}

/** The project of what is on screen, else the first. */
function projectHere(): Project | undefined {
  const at = route();
  const chat = currentChat();
  if (chat) return findProject(chat.server, findThread(chat)?.projectId);
  return at.name === "draft" ? findProject(at.server, at.projectId) : client().projects()[0];
}

const asked = signal<Asked | null>(null);

/** Opens the dialog for a pull request known already: by address, number or `owner/name/12`. */
export function askForPullRequest(project: { server: string; projectId: string }, reference: string, onStarted: NonNullable<Asked["onStarted"]>) {
  const found = untracked(() => findProject(project.server, project.projectId));
  if (found) asked.set({ project: found, reference, onStarted });
  else toast({ type: "info", title: "Add a project first" });
}

export function PullRequestHost() {
  registerCommands([
    {
      id: "thread.fromPullRequest",
      title: "New thread from pull request…",
      icon: "git-pull-request",
      run: () => {
        const project = projectHere();
        if (project) asked.set({ project });
        else toast({ type: "info", title: "Add a project first" });
      },
    },
  ]);
  return <If when={asked()}>{(shown) => <Form project={shown().project} reference={shown().reference} onStarted={shown().onStarted} onClose={() => asked.set(null)} />}</If>;
}
