// The first start after the intro: agents, what Orca has, a first project. Each step can be
// skipped, and all of it is in the settings later.
import { computed, signal, Text, untracked, View } from "nsh";
import { client, localKey, navigate, setSetting, type Provider } from "../../../shell/api";
import { AddProjectDialog } from "../../../shell/projects";
import { Button, Checkbox, Dialog, Icon, Progress, ProviderIcon, ScrollArea, SettingsRow, Spinner, type IconName } from "../../../ui";
import type { Account } from "../accounts/data";
import { attempt } from "../accounts/parts";
import { ProgramRow } from "../accounts/program";
import { SignInRow } from "../accounts/sign-in";
import { accountsData } from "../accounts/source";
import { programNames, usesCliProfile } from "../accounts/words";
import { choicesOf, openChatsOf, planOf, reportTotals, totalsText } from "../orca/plan";
import { orcaData } from "../orca/source";

type Step = "agents" | "orca" | "project";

const providers: readonly Provider[] = ["claude", "codex", "antigravity", "devin", "grok"];
const titles: Record<Step | "programs", string> = { agents: "Set up your agents", orca: "Move over from Orca", programs: "Take over your chats", project: "Add your first project" };
const descriptions: Record<Step | "programs", string> = {
  agents: "Each agent is its vendor's own program and signs in by itself. One is enough to start.",
  orca: "Orca is on this computer. Vanish can take over what you have there. It only reads, and nothing in Orca changes.",
  programs: "Vanish can go on with chats you had with Claude Code and Codex on this computer.",
  project: "A project is a folder your agents work in.",
};

const isReady = (account: Account) => account.enabled && account.installed && (account.auth.status === "authenticated" || (usesCliProfile(account.provider) && account.status === "ready"));

/** One row per account, and one per program that is not installed. */
const agentRows = (server: string) =>
  providers.flatMap((provider) => {
    const own = accountsData().accounts(server).filter((account) => account.provider === provider);
    return own.some((account) => account.installed) ? own : own.slice(0, 1);
  });

/** What "Set up all" still has to do. An agent that is installed and off stays as it is. */
const unready = (server: string) => agentRows(server).filter((account) => !usesCliProfile(account.provider) && (account.installed ? account.enabled && !isReady(account) : account.canInstall));

function AgentRow(props: { server: string; account: Account; signIn: boolean }) {
  const data = accountsData();
  const state = computed(() => (!props.account.enabled && usesCliProfile(props.account.provider) ? "off" : props.account.status === "checking" ? "here" : !props.account.installed ? "missing" : !props.account.enabled ? "off" : "here"));
  // The vendor's own account goes by the program's name here; one the owner added keeps its name.
  const title = () => (props.account.builtIn ? programNames[props.account.provider] : props.account.name);
  return (
    <View class="flex-row border-t border-border first:border-t-0">
      <ProviderIcon provider={props.account.provider} size="lg" class="ml-4 mt-3.5" />
      <View class="min-w-0 flex-1">
        {state() === "missing" ? (
          <ProgramRow server={props.server} account={props.account} />
        ) : state() === "off" ? (
          <SettingsRow title={title()} description={usesCliProfile(props.account.provider) ? "Use the account signed in through the CLI." : "Installed, and off until you want it."}>
            <Button size="sm" variant="outline" label="Turn on" accessibilityLabel={`Turn on ${title()}`} onPress={() => void attempt("Could not turn it on", () => data.change(props.server, props.account.id, { enabled: true }))} />
          </SettingsRow>
        ) : (
          <SignInRow server={props.server} account={props.account} title={title()} begin={props.signIn} />
        )}
      </View>
    </View>
  );
}

function Agents(props: { server: string; all: boolean }) {
  const data = accountsData();
  const phase = computed(() => data.state(props.server).phase);
  // One sign-in at a time: the next begins when this one is done.
  const turn = computed(() => (props.all ? unready(props.server).find((account) => account.installed && account.status !== "checking")?.id : undefined));
  return (
    <ScrollArea class="max-h-96 rounded-lg border border-border bg-card">
      {phase() === "ready" ? (
        <Each of={agentRows(props.server)} key={(account) => `${props.server}/${account.id}`}>
          {(account) => <AgentRow server={props.server} account={account()} signIn={turn() === account().id} />}
        </Each>
      ) : phase() === "failed" ? (
        <SettingsRow title="The agents could not be checked" description={data.state(props.server).message ?? undefined}>
          <Button size="sm" variant="outline" label="Try again" onPress={() => void attempt("Could not check the agents", () => data.refresh(props.server))} />
        </SettingsRow>
      ) : (
        <View class="flex-row items-center gap-2 px-4 py-4" accessibilityLiveRegion="polite">
          <Spinner size="sm" />
          <Text class="text-sm text-muted-foreground">Looking which agents are installed…</Text>
        </View>
      )}
    </ScrollArea>
  );
}

function Found(props: { icon: IconName; text: string }) {
  return (
    <View class="flex-row items-center gap-3">
      <Icon name={props.icon} />
      <Text class="min-w-0 flex-1 text-sm text-foreground">{props.text}</Text>
    </View>
  );
}

function FromOrca(props: { copies: boolean; onCopies: (on: boolean) => void }) {
  const data = orcaData();
  const plan = computed(() => (data.scan() ? planOf(data.scan()!, new Map()) : null));
  const open = () => (data.scan() ? openChatsOf(data.scan()!).length : 0);
  const place = () => (data.scan()?.from === "programs" ? "another program" : "Orca");
  const signIns = () => (data.scan()?.accounts ?? []).filter((account) => account.needsSignIn).length;
  const stage = computed(() => (data.progress() ? "moving" : data.report() ? "done" : plan() ? "found" : "looking"));
  const result = () => (data.report() ? reportTotals(data.report()!) : null);
  return (
    <View class="gap-3" accessibilityLiveRegion="polite">
      {stage() === "looking" ? (
        <View class="flex-row items-center gap-2">
          <Spinner size="sm" />
          <Text class="text-sm text-muted-foreground">Looking for projects and chats…</Text>
        </View>
      ) : stage() === "moving" ? (
        <View class="gap-2">
          <Text class="text-sm text-foreground">{`Moving over… ${data.progress()?.done ?? 0} of ${data.progress()?.total ?? 0}`}</Text>
          <Progress accessibilityLabel="Moving over" value={((data.progress()?.done ?? 0) / Math.max(1, data.progress()?.total ?? 1)) * 100} />
        </View>
      ) : stage() === "done" ? (
        <>
          <Found icon="circle-check" text={`${totalsText(result()?.added ?? { accounts: 0, servers: 0, projects: 0, chats: 0 })} added.`} />
          <If when={(result()?.counts.failed ?? 0) > 0}>
            <Found icon="circle-alert" text={`${result()?.counts.failed} failed. Settings, Import, says why and tries again.`} />
          </If>
        </>
      ) : (
        <View class="gap-3 rounded-lg border border-border bg-card p-4">
          <Found icon="folder-input" text={`${totalsText(plan()?.totals ?? { accounts: 0, servers: 0, projects: 0, chats: 0 })} ${data.scan()?.from === "programs" ? "of the last 30 days " : ""}can be taken over.`} />
          <If when={signIns() > 0}>
            <Found icon="user-round" text={`${signIns() === 1 ? "1 account needs" : `${signIns()} accounts need`} one sign-in in Vanish. The others work at once.`} />
          </If>
          <If when={open() > 0}>
            <View class="gap-1.5 border-t border-border pt-3">
              <Checkbox label={open() === 1 ? `Also copy the chat that is open in ${place()}` : `Also copy the ${open()} chats that are open in ${place()}`} checked={props.copies} onChange={props.onCopies} />
              <Text class="pl-6 text-xs text-muted-foreground">{open() === 1 ? `A copy goes on here. The chat ${place() === "Orca" ? "in Orca" : "there"} stays as it is.` : `Copies go on here. The chats ${place() === "Orca" ? "in Orca" : "there"} stay as they are.`}</Text>
            </View>
          </If>
        </View>
      )}
    </View>
  );
}

export function FirstRun() {
  const accounts = accountsData();
  const orca = orcaData();
  if (untracked(() => orca.phase()) === "unknown") void orca.look();
  const passed = signal<readonly Step[]>([]);
  const copies = signal(false);
  /** What the dialog for a project opens with, while it is open. */
  const adding = signal<"folder" | "clone" | null>(null);

  const server = () => client().connections()[0]?.server ?? localKey();
  const orcaKnown = computed(() => orca.phase() !== "unknown" && orca.phase() !== "looking");
  /** Chats that are old, or cannot be taken, are no reason for a step. */
  const nothing = computed(() => {
    const scan = orca.scan();
    return scan?.from === "programs" && !orca.report() && openChatsOf(scan).length === 0 && planOf(scan, new Map()).totals.chats === 0;
  });
  // A step that was shown stays counted, so that the numbers do not jump.
  const steps = computed<readonly Step[]>(() => {
    const list: Step[] = ["agents"];
    if (passed().includes("orca") || (orca.phase() !== "absent" && orca.phase() !== "failed" && !nothing())) list.push("orca");
    if (client().projects().length === 0 && !((orca.report() ? reportTotals(orca.report()!).added.projects : 0) > 0)) list.push("project");
    return list;
  });
  const step = computed<Step | null>(() => steps().find((item) => !passed().includes(item)) ?? null);
  const words = (at: Step) => (at === "orca" && orca.scan()?.from === "programs" ? "programs" : at);
  const ready = computed(() => accounts.accounts(server()).some(isReady));
  const moved = computed(() => orca.report() !== null);
  const moving = computed(() => orca.progress() !== null);

  const all = signal(false);
  const setUpAll = () => {
    all.set(true);
    for (const account of untracked(() => unready(server())))
      if (!account.installed) void attempt(`Could not install ${programNames[account.provider]}`, () => accounts.startInstall(untracked(server), account.id));
  };

  const finish = () => setSetting("firstRunPending", false);
  const next = () => {
    const at = untracked(step);
    if (at) passed.update((list) => [...list, at]);
    if (untracked(step) === null) finish();
  };
  const move = () => {
    const scan = untracked(() => orca.scan());
    if (!scan) return;
    const switched = new Map<string, boolean>();
    if (untracked(copies)) for (const chat of openChatsOf(scan)) switched.set(chat.key, true);
    void attempt("Could not move everything over", () => orca.move(choicesOf(scan, switched, planOf(scan, switched))));
  };

  return (
    <Each of={step() ? [step()!] : []} key={(at) => at}>
      {(at) => (
        <Dialog
          open
          size="xl"
          dismissible={false}
          title={titles[words(at())]}
          description={descriptions[words(at())]}
          onOpenChange={() => {}}
          footer={
            <View class="min-w-0 flex-1 flex-row items-center gap-2">
              <Text class="min-w-0 flex-1 text-xs text-muted-foreground">{orcaKnown() && steps().length > 1 ? `Step ${steps().indexOf(at()) + 1} of ${steps().length}` : ""}</Text>
              {at() === "agents" ? (
                <>
                  <If when={!all() && unready(server()).length > 1}>
                    <Button variant="ghost-muted" label="Set up all" hint="Install and sign in to each, one after the other" onPress={setUpAll} />
                  </If>
                  <Button variant={ready() ? "default" : "outline"} label={ready() ? "Continue" : "Skip"} onPress={next} />
                </>
              ) : at() === "project" ? (
                <Button variant="outline" label="Skip" onPress={next} />
              ) : moved() ? (
                <Button label="Continue" onPress={next} />
              ) : moving() ? (
                <Button variant="outline" label="Stop" onPress={() => orca.stop()} />
              ) : (
                <>
                  <Button
                    variant="ghost-muted"
                    label="Choose…"
                    accessibilityLabel="Choose what to take"
                    disabled={!orcaKnown()}
                    onPress={() => {
                      finish();
                      navigate({ name: "settings", page: "orca" });
                    }}
                  />
                  <Button variant="outline" label="Skip" onPress={next} />
                  <Button label="Move over" disabled={!orcaKnown()} onPress={move} />
                </>
              )}
            </View>
          }
        >
          {at() === "agents" ? (
            <Agents server={server()} all={all()} />
          ) : at() === "orca" ? (
            <FromOrca copies={copies()} onCopies={copies.set} />
          ) : (
            <View class="flex-row flex-wrap gap-2">
              <Button icon="folder" label="Choose folder…" onPress={() => adding.set("folder")} />
              <Button variant="outline" icon="git-branch" label="Clone repository…" onPress={() => adding.set("clone")} />
              <AddProjectDialog
                open={adding() !== null}
                server={server()}
                start={adding() ?? "folder"}
                onClose={() => adding.set(null)}
                onAdded={(project) => {
                  finish();
                  navigate({ name: "draft", server: project.server, projectId: project.projectId });
                }}
              />
            </View>
          )}
        </Dialog>
      )}
    </Each>
  );
}
