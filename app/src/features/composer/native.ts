// The composer's data from Rust: `Composer` of vanish-native as the signals and commands of data.ts.
import { cleanup, computed } from "nsh";
import { Composer, ComposerFiles, Connections, Machines, Sidebar, type ComposerFile, type ComposerMessage, type ComposerQueuedEdit } from "vanish-native";
import { liveValue, localKey, setting, type DraftContext } from "../../shell/api";
import { projectNotReady } from "../../shell/projects";
import type { Composing, NewFile, Outgoing, SlotFiles, Target } from "./data";

/** Generated types leave out what can be null; Rust always sends it. */
type Sent<T> = T extends readonly (infer I)[] ? Sent<I>[] : T extends object ? { [K in keyof T]-?: Sent<T[K]> } : T;

/** A piece of Rust's state as a signal. */
const live = <T>(now: () => T, onChange: (listener: () => void) => () => void) => liveValue({ now, onChange }) as unknown as () => Sent<T>;

async function read(file: NewFile): Promise<ComposerFile> {
  if ("path" in file) return { path: file.path, name: "", bytes: null };
  if ("file" in file) return { path: null, name: file.file.name, bytes: await file.file.bytes() };
  if ("text" in file) return { path: null, name: file.name, bytes: new TextEncoder().encode(file.text) };
  return { path: null, name: file.name, bytes: file.bytes, window: file.window };
}

const readAll = async (files: readonly NewFile[]) => [await Promise.all(files.map(read)), setting("resizeImageAttachments")] as const;

const outgoing = ({ attachments, selection, workspace, ...message }: Outgoing): ComposerMessage => ({
  ...message,
  attachments: [...attachments],
  selection: selection && { ...selection, options: [...selection.options] },
  workspace: workspace && { ...workspace, repositories: workspace.repositories && [...workspace.repositories] },
});

/** Rust keeps one state per target: composers of the same chat show the same. */
export function nativeComposing(target: Target): Composing {
  const { chat } = target;
  const rust = new Composer(chat?.server ?? target.server, chat?.thread ?? null, chat ? null : target.projectId);
  const slots = new Map<string, { files: SlotFiles; close: () => void }>();
  cleanup(() => {
    rust.close();
    for (const slot of slots.values()) slot.close();
  });
  const filesOf = (slot: string): SlotFiles => {
    const known = slots.get(slot);
    if (known) return known.files;
    const own = new ComposerFiles(chat!.server, chat!.thread, slot);
    let reading = 0;
    const files: SlotFiles = {
      attachments: live(() => own.attachments(), (listener) => own.onAttachments(listener)),
      // The listener may still show the empty slot from when the save took the files.
      editFileIds: () => reading ? null : own.attachments().map((file) => file.id),
      attach: async (added) => {
        reading++;
        try {
          return await own.attach(...(await readAll(added)));
        } finally {
          reading--;
        }
      },
      detach: (id) => own.detach(id),
      retryAttachment: (id) => own.retryAttachment(id),
      fileText: (id) => own.fileText(id),
      clear: () => own.clear(),
      moveToMessage: () => own.moveToMessage(),
    };
    slots.set(slot, { files, close: () => own.close() });
    return files;
  };
  const status = live(() => rust.status(), (listener) => rust.onStatus(listener));
  const choice = live(() => rust.choice(), (listener) => rust.onChoice(listener));
  const switchable = live(() => rust.switchable(), (listener) => rust.onSwitchable(listener));

  return {
    connected: computed(() => status().connected),
    server: computed(() => ({ label: status().server, givenUp: status().givenUp, reason: status().reason, remote: target.server !== localKey() })),
    reconnect: () => Connections.retry(target.server),
    disconnect: () => Machines.setEnabled(target.server, false),
    blocked: computed(() => status().blocked ?? projectNotReady(target.server, target.projectId)),
    started: computed(() => status().started),
    agent: computed(() => status().agent),
    releaseSession: (after) => Sidebar.releaseSession(target.chat!, after),
    startLike: (like) => rust.startLike(like.thread),
    turn: live(() => rust.turn(), (listener) => rust.onTurn(listener)),
    followUp: () => setting("followUpBehavior"),
    requests: live(() => rust.requests(), (listener) => rust.onRequests(listener)),
    queue: live(() => rust.queue(), (listener) => rust.onQueue(listener)),
    goal: live(() => rust.goal(), (listener) => rust.onGoal(listener)),
    nextPrompt: live(() => rust.nextPrompt(), (listener) => rust.onNextPrompt(listener)),
    dismissNextPrompt: () => rust.dismissNextPrompt(),
    notices: live(() => rust.notices(), (listener) => rust.onNotices(listener)),
    context: live(() => rust.context(), (listener) => rust.onContext(listener)),
    compaction: live(() => rust.compaction(), (listener) => rust.onCompaction(listener)),
    providers: live(() => rust.providers(), (listener) => rust.onProviders(listener)),
    favorites: live(() => rust.favorites(), (listener) => rust.onFavorites(listener)),
    selection: computed(() => choice().selection),
    runtimeMode: computed(() => choice().runtimeMode),
    interactionMode: computed(() => choice().interactionMode),
    machines: live(() => rust.machines(), (listener) => rust.onMachines(listener)),
    canSwitchTo: (instanceId) => switchable().includes(instanceId),
    attachments: live(() => rust.attachments(), (listener) => rust.onAttachments(listener)),
    stashed: live(() => rust.stashed(), (listener) => rust.onStashed(listener)),

    setFavorite: (model, on) => rust.setFavorite(model, on),
    leastBusy: () => rust.leastBusy(),
    history: (before) => rust.history(before),
    modeLimits: () => rust.modeLimits(),
    contextParts: async () => (await rust.contextParts()) as Sent<Awaited<ReturnType<Composer["contextParts"]>>>,
    filesOf,
    attach: async (files) => rust.attach(...(await readAll(files))),
    detach: (id) => rust.detach(id),
    retryAttachment: (id) => rust.retryAttachment(id),
    fileText: (id) => rust.fileText(id),
    hasKey: (text) => rust.hasKey(text),
    onlyKey: (text) => rust.onlyKey(text),
    pastedChat: (text) => rust.pastedChat(text),
    secure: (text) => rust.secure(text),
    storeSecret: (name, value) => rust.storeSecret(name, value),
    skillsRead: live(() => rust.skills(), (listener) => rust.onSkills(listener)),
    workIn: (worktree) => rust.workIn(worktree),
    suggest: async (marker, query, atStart) => (await rust.suggest(marker === ":" ? "$" : marker, query, atStart, setting("showSkillsInSlashMenu"))) as Sent<Awaited<ReturnType<Composer["suggest"]>>>,
    skillText: (name) => rust.skillText(name),
    setSelection: (selection) => rust.setSelection({ ...selection, options: [...selection.options] }),
    setRuntimeMode: (mode) => rust.setRuntimeMode(mode),
    setInteractionMode: (mode) => rust.setInteractionMode(mode),
    stage: (message, models, deferred) => rust.stage(outgoing(message), models.map((model) => ({ ...model, options: [...model.options] })), deferred),
    send: (id) => rust.send(id),
    sendToModels: (id) => rust.sendToModels(id) as Promise<(string | null)[]>,
    stop: () => rust.stop(),
    resume: () => rust.resume(),
    sendQueued: (runId) => rust.sendQueued(runId),
    openQueued: (runId, slot) => {
      const opened = rust.openQueued(runId, slot) as Sent<ComposerQueuedEdit> | null;
      return opened && { ...opened, contexts: opened.contexts as unknown as DraftContext[] };
    },
    closeQueued: (runId) => rust.closeQueued(runId),
    editQueued: (runId, slot, { text, contexts, selection, modes }) => rust.editQueued(runId, slot, { text, contexts, selection: selection && { ...selection, options: [...selection.options] }, modes }),
    moveQueued: (runId, before) => rust.moveQueued(runId, before),
    removeQueued: (runId) => rust.removeQueued(runId),
    decide: (request, decision, feedback) => rust.decide(request.chat.thread, request.id, decision, feedback),
    answer: (request, answers, files) => rust.answer(request.chat.thread, request.id, answers, [...files]),
    dismissQuestion: (request) => rust.dismissQuestion(request.chat.thread, request.id),
    implement: (request, newChat) => rust.implement(request.id, newChat),
    dismissPlan: async (request) => rust.dismissPlan(request.id),
    answerSecret: (request, values) => rust.answerSecret(request.id, values),
    refreshHandoff: (request) => rust.refreshHandoff(request.id),
    answerHandoff: (request, selection, prompt, revision) => rust.answerHandoff(request.id, selection, prompt, revision),
    act: (notice, action) => rust.act(notice, action),
    setGoal: (action) => rust.setGoal(action),
    stash: (text, slot) => rust.stash(text, slot),
    unstash: (id, before) => rust.unstash(id, before),
    finishUnstash: (id, generation) => rust.finishUnstash(id, generation),
    dropStashed: (id) => rust.dropStashed(id),
    startSideChat: (text) => rust.startSideChat(text),
    fork: () => rust.fork(),
  };
}
