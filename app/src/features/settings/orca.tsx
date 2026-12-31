// Moving over from Orca, or without it from Claude Code and Codex themselves: what is there, what to
// take, and what became of each item. Vanish only reads there, and doing it again adds only what is
// missing.
import { computed, List, signal, Text, untracked, View, type ListRef } from "nsh";
import { Button as Press } from "nsh/base";
import { Button, Checkbox, cx, EmptyState, focusRing, Icon, Progress, ProviderIcon, SearchInput, Skeleton, Tabs } from "../../ui";
import type { IconName } from "../../ui";
import { attempt, useNow } from "./accounts/parts";
import { Email } from "./accounts/sign-in";
import { ago } from "./accounts/words";
import type { OrcaAccount, OrcaChat, OrcaOutcome, OrcaProject, OrcaScan, OrcaServer } from "./orca/data";
import { chatsByProject, choicesOf, obstacle, openChatsOf, outcomeText, planOf, recoverable, reportTotals, totalsText, type Switched } from "./orca/plan";
import { orcaData } from "./orca/source";

type Filter = "all" | "added" | "skipped" | "failed";

type Row =
  | { key: string; kind: "heading"; title: string; text: string }
  | { key: string; kind: "account"; account: OrcaAccount }
  | { key: string; kind: "server"; server: OrcaServer }
  | { key: string; kind: "project"; project: OrcaProject | null; chats: number; open: boolean }
  | { key: string; kind: "chat"; chat: OrcaChat; blocked: string | null; reason: string | null }
  | { key: string; kind: "left"; what: string; reason: string };

/** The key of the group of chats whose folder nobody knows. */
const HOMELESS = "";

const isWanted = (outcome: OrcaOutcome | undefined, filter: Filter) =>
  filter === "all" || (outcome !== undefined && (filter === "added" ? outcome.type === "added" || outcome.type === "refreshed" : filter === "failed" ? outcome.type === "failed" : outcome.type === "skipped"));

function rowsOf(scan: OrcaScan, query: string, opened: ReadonlySet<string>, outcomes: ReadonlyMap<string, OrcaOutcome> | null, filter: Filter): Row[] {
  const wanted = query.trim().toLowerCase();
  const matches = (...texts: (string | undefined)[]) => !wanted || texts.some((text) => text?.toLowerCase().includes(wanted));
  const shown = (key: string) => isWanted(outcomes?.get(key), filter);
  const rows: Row[] = [];
  const accounts = scan.accounts.filter((account) => shown(account.key) && matches(account.label, account.organization));
  if (accounts.length > 0) {
    rows.push({ key: "heading:accounts", kind: "heading", title: "Accounts", text: "Used where they are, so you stay signed in. The login files are never opened." });
    for (const account of accounts) rows.push({ key: account.key, kind: "account", account });
  }
  const servers = scan.servers.filter((server) => shown(server.key) && matches(server.label, server.host));
  if (servers.length > 0) {
    rows.push({ key: "heading:servers", kind: "heading", title: "Servers", text: "Reached with ssh as before. Nothing is installed there until you connect." });
    for (const server of servers) rows.push({ key: server.key, kind: "server", server });
  }
  const chats = chatsByProject(scan);
  const groups: Row[] = [];
  const addGroup = (project: OrcaProject | null, key: string) => {
    const all = chats.get(key) ?? [];
    const found = all.filter((chat) => shown(chat.key) && matches(chat.title));
    const named = project !== null && shown(key) && matches(project.name, project.path);
    if (!named && found.length === 0) return;
    const narrowed = wanted !== "" || filter !== "all";
    const open = narrowed ? found.length > 0 : opened.has(key);
    groups.push({ key: `group:${key}`, kind: "project", project, chats: all.length, open });
    if (!open) return;
    for (const chat of found) {
      const reason = chat.historyOnly === undefined ? null : (scan.reasons[chat.historyOnly] ?? null);
      const history = recoverable(scan, chat, project ?? undefined);
      groups.push({ key: chat.key, kind: "chat", chat, blocked: history ? null : obstacle(project ?? undefined, reason), reason });
    }
  };
  for (const project of scan.projects) addGroup(project, project.key);
  if (chats.has(HOMELESS)) addGroup(null, HOMELESS);
  if (groups.length > 0) rows.push({ key: "heading:projects", kind: "heading", title: "Projects and chats", text: "Projects stay in their folders. You can also keep histories that cannot be continued." }, ...groups);
  if (!wanted && filter === "all" && scan.leftOut.length > 0) {
    rows.push({ key: "heading:left", kind: "heading", title: "Not moved", text: "Seen in Orca, and of no use in Vanish." });
    for (const item of scan.leftOut) rows.push({ key: `left:${item.what}`, kind: "left", ...item });
  }
  return rows;
}

const outcomeMarks: Record<OrcaOutcome["type"], { icon: IconName; tone: "success" | "muted" | "destructive" }> = {
  added: { icon: "circle-check", tone: "success" },
  refreshed: { icon: "circle-check", tone: "success" },
  alreadyThere: { icon: "check", tone: "muted" },
  skipped: { icon: "minus", tone: "muted" },
  failed: { icon: "circle-alert", tone: "destructive" },
};

const already: OrcaOutcome = { type: "alreadyThere" };

/** The box of an item. A sign instead for one that is in Vanish already, and after the move for what became of it. */
function Mark(props: { taken: boolean; partly?: boolean; disabled?: boolean; present: boolean; outcome: OrcaOutcome | undefined; label: string; onChange: (on: boolean) => void }) {
  // Every tick makes a new plan, and most rows stay as they are in it.
  const taken = computed(() => props.taken);
  const partly = computed(() => props.partly ?? false);
  return (
    <If when={props.outcome ?? (props.present ? already : undefined)} else={<Checkbox checked={taken()} indeterminate={partly()} disabled={props.disabled} accessibilityLabel={props.label} onChange={props.onChange} />}>
      {(outcome) => <Icon name={outcomeMarks[outcome().type].icon} tone={outcomeMarks[outcome().type].tone} />}
    </If>
  );
}

function Note(props: { text: string | null; bad?: boolean }) {
  return <If when={props.text}>{(text) => <Text class={cx("text-xs", props.bad ? "text-destructive-foreground" : "text-muted-foreground")}>{text()}</Text>}</If>;
}

function Items(props: { scan: OrcaScan }) {
  const data = orcaData();
  const now = useNow();
  const query = signal("");
  const filter = signal<Filter>("all");
  const opened = signal<ReadonlySet<string>>(new Set());
  const switched = signal<Switched>(new Map());
  const plan = computed(() => planOf(props.scan, switched()));
  const outcomes = computed(() => {
    const report = data.report();
    return report ? new Map(report.items.map((item) => [item.key, item.outcome])) : null;
  });
  const totals = computed(() => (data.report() ? reportTotals(data.report()!) : null));
  const rows = computed(() => rowsOf(props.scan, query(), opened(), outcomes(), filter()));
  const moving = computed(() => data.progress() !== null);
  const finished = computed(() => totals() !== null);
  const stage = computed(() => (moving() ? "moving" : finished() ? "finished" : "choosing"));
  const openChats = computed(() => openChatsOf(props.scan));
  const fromOrca = () => props.scan.from === "orca";
  /** Where a chat is open: Orca, or whatever runs Claude Code or Codex. */
  const place = () => (fromOrca() ? "Orca" : "another program");
  /** A chat that is here already gets what was written in Orca since. */
  const refreshable = computed(() => props.scan.chats.some((chat) => plan().present.has(chat.key)));
  const copying = computed(() => openChats().filter((chat) => plan().taken.has(chat.key)).length);

  let list: ListRef | undefined;
  /** Other rows than before are read from the first one. */
  const narrow = (change: () => void) => {
    const filled = () => untracked(rows).length > 0;
    const stays = filled();
    change();
    if (stays && filled()) list?.scrollToIndex({ index: 0, animated: false });
  };
  const search = (text: string) => narrow(() => query.set(text));
  const outcome = (key: string) => outcomes()?.get(key);
  const turn = (key: string, on: boolean) => switched.update((map) => new Map(map).set(key, on));
  const turnProject = (project: OrcaProject, on: boolean) =>
    switched.update((map) => {
      const next = new Map(map).set(project.key, on);
      // Its chats follow the usual rules again.
      for (const chat of untracked(() => props.scan).chats) if (chat.project === project.key) next.delete(chat.key);
      return next;
    });
  const turnChat = (chat: OrcaChat, on: boolean) =>
    switched.update((map) => {
      const next = new Map(map).set(chat.key, on);
      if (!on || chat.project === undefined || untracked(() => props.scan).projects.some((p) => p.key === chat.project && p.missing) || (map.get(chat.project) ?? !untracked(plan).removed.has(chat.project))) return next;
      // The project was off, and with it the other chats: they stay off.
      next.set(chat.project, true);
      for (const other of untracked(() => props.scan).chats) if (other.project === chat.project && other.key !== chat.key) next.set(other.key, false);
      return next;
    });
  const turnHistories = (on: boolean) =>
    switched.update((map) => {
      const next = new Map(map);
      const { present, removed } = untracked(plan);
      for (const chat of untracked(() => props.scan).chats) {
        if (chat.project !== undefined || chat.historyOnly === undefined || present.has(chat.key)) continue;
        if (!on || !removed.has(chat.key)) next.set(chat.key, on);
      }
      return next;
    });
  const turnOpen = (on: boolean) =>
    switched.update((map) => {
      const next = new Map(map);
      for (const chat of untracked(openChats)) next.set(chat.key, on);
      return next;
    });
  const toggleOpen = (key: string) =>
    opened.update((keys) => {
      const next = new Set(keys);
      if (!next.delete(key)) next.add(key);
      return next;
    });
  const move = () => {
    filter.set("all");
    void attempt("Could not move everything over", () => data.move(choicesOf(props.scan, untracked(switched), untracked(plan))));
  };
  const again = () => {
    switched.set(new Map());
    filter.set("all");
    void data.look();
  };
  /** Where an item stands before a move, when it is not simply new. */
  const standing = (key: string) => (plan().present.has(key) ? "In Vanish already." : plan().removed.has(key) && !plan().taken.has(key) ? "You removed it in Vanish. Tick it to take it again." : null);
  const chatNote = (row: Extract<Row, { kind: "chat" }>) => {
    const became = outcome(row.key);
    if (became?.type === "skipped" && row.blocked) return row.blocked;
    if (!became && standing(row.key)) return standing(row.key);
    if (became) return became.type === "added" && row.chat.open && !row.reason ? `Added as a copy. The chat ${fromOrca() ? "in Orca" : "there"} stays as it is.` : outcomeText(became);
    if (row.blocked) return row.blocked;
    if (row.reason) return `${row.reason} It can be taken for reading only.`;
    return row.chat.open ? `Open in ${place()} now. Vanish continues a copy: both go on, and neither sees what the other writes.` : null;
  };
  const accountNote = (account: OrcaAccount) => {
    const became = outcome(account.key);
    const lent = "Its sign-in is in Orca's data folder. If you remove Orca, keep that folder or add the account again in Vanish.";
    if (!became) return standing(account.key) ?? (account.needsSignIn ? "Needs one sign-in in Vanish: Orca keeps this one to itself." : account.inOrcaFolder ? lent : null);
    if (became.type !== "added") return outcomeText(became);
    return account.needsSignIn ? "Added. Sign in to it once, under Providers." : account.inOrcaFolder ? `Added. ${lent}` : "Added";
  };
  const share = () => {
    const progress = data.progress();
    return progress ? (progress.done / Math.max(1, progress.total)) * 100 : 0;
  };

  return (
    <View class="min-h-0 flex-1 gap-3">
      <View class="flex-row flex-wrap items-center gap-3">
        <SearchInput class="min-w-48 flex-1" accessibilityLabel="Search projects and chats" placeholder="Search projects and chats" value={query()} onChange={search} onKeyDown={(key) => key === "Escape" && search("")} />
        {stage() === "finished" ? (
          <Tabs
            accessibilityLabel="Which items"
            value={filter()}
            onChange={(value) => narrow(() => filter.set(value as Filter))}
            tabs={[
              { value: "all", label: "All" },
              { value: "added", label: `Added ${(totals()?.counts.added ?? 0) + (totals()?.counts.refreshed ?? 0)}` },
              { value: "skipped", label: `Not taken ${totals()?.counts.skipped ?? 0}` },
              { value: "failed", label: `Failed ${totals()?.counts.failed ?? 0}` },
            ]}
          />
        ) : null}
      </View>
      <If when={stage() === "choosing" && openChats().length > 0}>
        <View class="flex-row items-start gap-3 rounded-lg border border-border bg-card px-4 py-3">
          <Icon name="info" tone="info" class="mt-0.5" />
          <View class="min-w-0 flex-1 gap-0.5">
            <Text class="text-sm font-medium text-foreground">{openChats().length === 1 ? `1 chat is open in ${place()}` : `${openChats().length} chats are open in ${place()}`}</Text>
            <Text class="text-xs text-muted-foreground">
              {openChats().length === 1
                ? `Two programs must not write one chat. Close it ${fromOrca() ? "in Orca" : "there"} and look again, or go on with a copy here. The copy and the chat ${fromOrca() ? "in Orca" : "there"} then no longer follow each other.`
                : `Two programs must not write one chat. Close them ${fromOrca() ? "in Orca" : "there"} and look again, or go on with copies here. The copies and the chats ${fromOrca() ? "in Orca" : "there"} then no longer follow each other.`}
            </Text>
          </View>
          <Checkbox label={openChats().length === 1 ? "Take a copy" : "Take copies"} checked={copying() === openChats().length} indeterminate={copying() > 0 && copying() < openChats().length} onChange={turnOpen} />
        </View>
      </If>
      <Each of={props.scan.warnings} key={(warning) => warning}>
        {(warning) => (
          <View class="flex-row items-start gap-2 px-1">
            <Icon name="triangle-alert" size="sm" tone="warning" class="mt-0.5" />
            <Text class="min-w-0 flex-1 text-xs text-muted-foreground">{warning()}</Text>
          </View>
        )}
      </Each>
      <View class="min-h-0 flex-1 overflow-hidden rounded-2xl border border-border bg-card">
        <If when={rows().length > 0} else={<EmptyState class="flex-1" title={query() ? "No project or chat matches" : "Nothing here"} />}>
          <List ref={(node: ListRef) => (list = node)} each={rows()} keyExtractor={(row) => row.key} estimatedItemSize={40} class="flex-1" accessibilityLabel="What was found">
            {(row) => {
              const kind = computed(() => row().kind);
              // A cell is used again for a row of another kind; until its content is exchanged, the old
              // content keeps the row it had.
              const held = new Map<Row["kind"], Row>();
              const at = <K extends Row["kind"]>(wanted: K) => {
                const now = row();
                if (now.kind === wanted) held.set(wanted, now);
                return held.get(wanted) as Extract<Row, { kind: K }>;
              };
              return (
                <View class="px-4">
                  {kind() === "heading" ? (
                    <View class="gap-0.5 pt-4 pb-1.5">
                      <Text class="text-sm font-medium text-foreground" role="header">{at("heading").title}</Text>
                      <Text class="text-xs text-muted-foreground">{at("heading").text}</Text>
                    </View>
                  ) : kind() === "account" ? (
                    <View class="min-h-10 flex-row items-center gap-3 py-1">
                      <Mark taken={plan().taken.has(row().key)} present={plan().present.has(row().key)} disabled={moving()} outcome={outcome(row().key)} label={`Take the account ${at("account").account.label}`} onChange={(on) => turn(row().key, on)} />
                      <ProviderIcon provider={at("account").account.provider} />
                      <View class="min-w-0 flex-1">
                        <View class="flex-row items-center gap-2">
                          <Each of={[at("account").account.label]} key={(label) => label}>
                            {(label) => (label().includes("@") ? <Email email={label()} /> : <Text class="text-sm text-foreground">{label()}</Text>)}
                          </Each>
                          <Text class="min-w-0 shrink text-xs text-muted-foreground truncate">{at("account").account.organization ?? ""}</Text>
                        </View>
                        <Note bad={outcome(row().key)?.type === "failed"} text={accountNote(at("account").account)} />
                      </View>
                    </View>
                  ) : kind() === "server" ? (
                    <View class="min-h-10 flex-row items-center gap-3 py-1">
                      <Mark taken={plan().taken.has(row().key)} present={plan().present.has(row().key)} disabled={moving()} outcome={outcome(row().key)} label={`Take the server ${at("server").server.label}`} onChange={(on) => turn(row().key, on)} />
                      <Icon name="server" />
                      <View class="min-w-0 flex-1">
                        <Text class="text-sm text-foreground truncate">{at("server").server.label}</Text>
                        <Text class="text-xs text-muted-foreground truncate">
                          {outcome(row().key) ? outcomeText(outcome(row().key)!) : standing(row().key) ?? `${at("server").server.user ? `${at("server").server.user}@` : ""}${at("server").server.host}${at("server").server.port === 22 ? "" : `:${at("server").server.port}`}`}
                        </Text>
                      </View>
                    </View>
                  ) : kind() === "project" ? (
                    <View class="min-h-10 flex-row items-center gap-3 border-t border-border py-1">
                      <If when={at("project").project} else={
                        <If when={props.scan.from === "orca" && props.scan.recoverHistory && !query().trim() && !finished() && plan().counts.get(HOMELESS)?.possible} else={<View class="size-4" />}>
                          <Checkbox accessibilityLabel="Take histories without a project" disabled={moving()}
                            checked={plan().counts.get(HOMELESS)?.taken === plan().counts.get(HOMELESS)?.possible}
                            indeterminate={(plan().counts.get(HOMELESS)?.taken ?? 0) > 0 && plan().counts.get(HOMELESS)?.taken !== plan().counts.get(HOMELESS)?.possible}
                            onChange={turnHistories} />
                        </If>
                      }>
                        {(project) => (
                          <Mark
                            taken={plan().taken.has(project().key)}
                            partly={plan().taken.has(project().key) && (plan().counts.get(project().key)?.taken ?? 0) < (plan().counts.get(project().key)?.possible ?? 0)}
                            disabled={moving() || project().missing}
                            present={plan().present.has(project().key)}
                            outcome={outcome(project().key)}
                            label={`Take the project ${project().name}`}
                            // A box that is partly ticked would only ever go to ticked.
                            onChange={() => turnProject(project(), !untracked(plan).taken.has(project().key))}
                          />
                        )}
                      </If>
                      <Press
                        class={cx("min-h-8 min-w-0 flex-1 flex-row items-center gap-2 rounded-md px-1 hover:bg-accent", focusRing)}
                        expanded={at("project").open}
                        disabled={at("project").chats === 0}
                        accessibilityLabel={`Chats of ${at("project").project?.name ?? "no project"}`}
                        onPress={() => toggleOpen(at("project").project?.key ?? HOMELESS)}
                      >
                        <Icon name={at("project").open ? "chevron-down" : "chevron-right"} size="sm" class={at("project").chats === 0 ? "opacity-0" : ""} />
                        <View class="min-w-0 flex-1">
                          <View class="flex-row items-center gap-2">
                            <Text class="min-w-0 shrink text-sm font-medium text-foreground truncate">{at("project").project?.name ?? "Not in a project"}</Text>
                            <Text class="min-w-0 flex-1 text-xs text-muted-foreground truncate">{at("project").project?.path ?? ""}</Text>
                          </View>
                          <Note
                            bad={outcome(at("project").project?.key ?? "")?.type === "failed"}
                            text={(() => {
                              const project = at("project").project;
                              const became = project && outcome(project.key);
                              if (became) return outcomeText(became);
                              const recover = props.scan.from === "orca" && props.scan.recoverHistory;
                              if (!project) return recover ? "Keep selected histories without a project. No session will be resumed." : "These chats cannot be taken over. Each says why.";
                              if (standing(project.key)) return standing(project.key);
                              if (project.missing) return recover && at("project").chats ? "Folder missing. Select individual histories to keep without a project." : "Its folder no longer exists.";
                              if (project.hidden) return "Hidden in Orca.";
                              if (project.fromChats && fromOrca()) return "Not a project in Orca. Chats were held in this folder.";
                              return project.worktrees.length > 0 ? `With ${project.worktrees.length === 1 ? "1 worktree" : `${project.worktrees.length} worktrees`}` : null;
                            })()}
                          />
                        </View>
                        <Text class="text-xs text-muted-foreground">
                          {(() => {
                            const { project, chats } = at("project");
                            if (chats === 0) return "No chats";
                            const { taken, present } = plan().counts.get(project?.key ?? HOMELESS) ?? { taken: 0, present: 0 };
                            if (!finished() && present > 0) return present === chats ? `${chats === 1 ? "1 chat" : `${chats} chats`} in Vanish` : `${taken} of ${chats - present} new ${chats - present === 1 ? "chat" : "chats"}`;
                            return finished() ? (chats === 1 ? "1 chat" : `${chats} chats`) : `${taken} of ${chats} ${chats === 1 ? "chat" : "chats"}`;
                          })()}
                        </Text>
                      </Press>
                    </View>
                  ) : kind() === "chat" ? (
                    <View class="min-h-9 flex-row items-center gap-3 py-1 pl-7">
                      <If when={at("chat").blocked === null || outcome(row().key) || plan().present.has(row().key)} else={<View class="size-4" />}>
                        <Mark taken={plan().taken.has(row().key)} present={plan().present.has(row().key)} disabled={moving()} outcome={outcome(row().key)} label={`Take the chat ${at("chat").chat.title}`} onChange={(on) => turnChat(at("chat").chat, on)} />
                      </If>
                      <ProviderIcon provider={at("chat").chat.provider} size="sm" />
                      <View class="min-w-0 flex-1">
                        <Text class={cx("text-sm truncate", at("chat").blocked ? "text-muted-foreground" : "text-foreground")}>{at("chat").chat.title}</Text>
                        <Note bad={outcome(row().key)?.type === "failed"} text={chatNote(at("chat"))} />
                      </View>
                      <Text class="text-xs text-muted-foreground">{ago(Date.parse(at("chat").chat.updatedAt), now())}</Text>
                    </View>
                  ) : (
                    <View class="gap-0.5 py-1.5">
                      <Text class="text-sm text-foreground">{at("left").what}</Text>
                      <Text class="text-xs text-muted-foreground">{at("left").reason}</Text>
                    </View>
                  )}
                </View>
              );
            }}
          </List>
        </If>
      </View>
      <View class="min-h-8 flex-row flex-wrap items-center gap-3 px-1" accessibilityLiveRegion="polite">
        {stage() === "moving" ? (
          <>
            <View class="min-w-40 flex-1 gap-1.5">
              <Text class="text-sm text-foreground">{`Moving over… ${data.progress()?.done ?? 0} of ${data.progress()?.total ?? 0}`}</Text>
              <Progress accessibilityLabel="Moving over" value={share()} />
            </View>
            <Button variant="outline" label="Stop" hint="What was moved stays. The next time goes on from there" onPress={() => data.stop()} />
          </>
        ) : stage() === "finished" ? (
          <>
            <View class="min-w-40 flex-1 gap-0.5">
              <Text class="text-sm font-medium text-foreground">{`${totalsText(totals()?.added ?? { accounts: 0, servers: 0, projects: 0, chats: 0 })} added`}</Text>
              <Text class="text-xs text-muted-foreground">
                {[
                  (totals()?.counts.refreshed ?? 0) > 0 && `${totals()?.counts.refreshed} brought up to date`,
                  (totals()?.counts.alreadyThere ?? 0) > 0 && `${totals()?.counts.alreadyThere} were in Vanish already`,
                  (totals()?.counts.failed ?? 0) > 0 && `${totals()?.counts.failed} failed`,
                  fromOrca() && "Orca is as it was",
                ].filter(Boolean).join(" · ")}
              </Text>
            </View>
            <Button variant="outline" icon="refresh-cw" label="Look again" onPress={again} />
          </>
        ) : (
          <>
            <Text class="min-w-40 flex-1 text-sm text-muted-foreground">
              {[plan().taken.size > 0 ? totalsText(plan().totals) : "Nothing new", plan().present.size > 0 && `${plan().present.size} in Vanish already`].filter(Boolean).join(" · ")}
            </Text>
            <Button size="icon" variant="outline" icon="refresh-cw" accessibilityLabel="Look again" hint="Look again" onPress={again} />
            <Button label={plan().taken.size === 0 && refreshable() ? "Bring chats up to date" : "Move over"} disabled={plan().taken.size === 0 && !refreshable()} onPress={move} />
          </>
        )}
      </View>
    </View>
  );
}

function Looking() {
  return (
    <View class="gap-4 rounded-2xl border border-border bg-card p-4" accessibilityLabel="Looking for projects and chats">
      <Text class="text-sm text-muted-foreground">Looking for projects and chats…</Text>
      <Each of={[0, 1, 2, 3, 4]} key={(index) => index}>
        {() => (
          <View class="flex-row items-center gap-3">
            <Skeleton class="size-4" />
            <Skeleton class="h-4 w-2/3" />
          </View>
        )}
      </Each>
    </View>
  );
}

export function OrcaPage() {
  const data = orcaData();
  const phase = computed(() => data.phase());
  // Orca may have changed since the last visit; a report and a running move stay.
  if (untracked(() => !data.progress() && !data.report())) void data.look();
  const look = () => void data.look();
  return (
    <View class="min-h-0 flex-1 items-center px-6 pt-6 pb-4">
      <View class="min-h-0 w-full max-w-212 flex-1 gap-4">
        <View class="gap-0.5 px-1">
          <Text class="text-base font-semibold text-foreground" role="header">{data.scan()?.from === "programs" ? "Take over chats" : "Move from Orca"}</Text>
          <Text class="text-sm text-muted-foreground">
            {data.scan()?.from === "programs"
              ? "Orca is not on this computer, but there are chats of Claude Code and Codex. Vanish can go on with them. Those of the last 30 days are ticked."
              : "Take your projects, chats, accounts and servers with you. Vanish only reads from Orca, and you can do this again at any time."}
          </Text>
        </View>
        {phase() === "found" ? (
          <If when={data.scan()}>{(scan) => <Items scan={scan()} />}</If>
        ) : phase() === "absent" ? (
          <View><EmptyState class="min-h-80" icon="folder-input" title="Nothing to move over" description="Orca is not on this computer, and there are no chats of Claude Code or Codex." actions={<Button variant="outline" icon="refresh-cw" label="Look again" onPress={look} />} /></View>
        ) : phase() === "failed" ? (
          <View><EmptyState class="min-h-80" icon="circle-alert" title="The chats could not be read" description={data.message() ?? undefined} actions={<Button variant="outline" icon="refresh-cw" label="Try again" onPress={look} />} /></View>
        ) : (
          <Looking />
        )}
      </View>
    </View>
  );
}
