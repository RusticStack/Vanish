// The composer's data from Rust: `Composer` of vanish-native as the signals and commands of data.ts.
import { cleanup, computed } from "nsh";
import { Composer, Connections, Machines, type ComposerFile } from "vanish-native";
import { liveValue, setting } from "../../shell/api";
import type { Composing, NewFile, Target } from "./data";

/** Generated types leave out what can be null; Rust always sends it. */
type Sent<T> = T extends readonly (infer I)[] ? Sent<I>[] : T extends object ? { [K in keyof T]-?: Sent<T[K]> } : T;

/** A piece of Rust's state as a signal. */
const live = <T>(now: () => T, onChange: (listener: (value: T) => void) => () => void) => liveValue({ now, onChange }) as unknown as () => Sent<T>;

async function read(file: NewFile): Promise<ComposerFile> {
  if ("path" in file) return { path: file.path, name: "", bytes: null };
  if ("file" in file) return { path: null, name: file.file.name, bytes: await file.file.bytes() };
  if ("text" in file) return { path: null, name: file.name, bytes: new TextEncoder().encode(file.text) };
  return { path: null, name: file.name, bytes: file.bytes, window: file.window };
}

/** Rust keeps one state per target: composers of the same chat show the same. */
export function nativeComposing(target: Target): Composing {
  const { chat } = target;
  const rust = new Composer(chat?.server ?? target.server, chat?.thread ?? null, chat ? null : target.projectId);
  cleanup(() => rust.close());
  const status = live(() => rust.status(), (listener) => rust.onStatus(listener));
  const choice = live(() => rust.choice(), (listener) => rust.onChoice(listener));
  const switchable = live(() => rust.switchable(), (listener) => rust.onSwitchable(listener));

  return {
    connected: computed(() => status().connected),
    server: computed(() => ({ label: status().server, givenUp: status().givenUp, reason: status().reason, remote: target.server !== "local" })),
    reconnect: () => Connections.retry(target.server),
    disconnect: () => Machines.setEnabled(target.server, false),
    blocked: computed(() => status().blocked),
    started: computed(() => status().started),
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
    moveTo: async (to) => rust.moveTo(to.server, to.projectId),
    history: (before) => rust.history(before),
    modeLimits: () => rust.modeLimits(),
    attach: async (files) => rust.attach(await Promise.all(files.map(read)), setting("resizeImageAttachments")),
    detach: (id) => rust.detach(id),
    retryAttachment: (id) => rust.retryAttachment(id),
    hasKey: (text) => rust.hasKey(text),
    onlyKey: (text) => rust.onlyKey(text),
    pastedChat: (text) => rust.pastedChat(text),
    secure: (text) => rust.secure(text),
    storeSecret: (name, value) => rust.storeSecret(name, value),
    suggest: async (marker, query, atStart) => (await rust.suggest(marker === ":" ? "$" : marker, query, atStart, setting("showSkillsInSlashMenu"))) as Sent<Awaited<ReturnType<Composer["suggest"]>>>,
    skillText: (name) => rust.skillText(name),
    setSelection: (selection) => rust.setSelection({ ...selection, options: [...selection.options] }),
    setRuntimeMode: (mode) => rust.setRuntimeMode(mode),
    setInteractionMode: (mode) => rust.setInteractionMode(mode),
    send: ({ attachments, selection, workspace, ...message }) =>
      rust.send({
        ...message,
        attachments: [...attachments],
        selection: selection && { ...selection, options: [...selection.options] },
        workspace: workspace && { ...workspace, repositories: workspace.repositories && [...workspace.repositories] },
      }),
    stop: () => rust.stop(),
    resume: () => rust.resume(),
    sendQueued: (runId) => rust.sendQueued(runId),
    editQueued: (runId, text) => rust.editQueued(runId, text),
    moveQueued: (runId, before) => rust.moveQueued(runId, before),
    removeQueued: (runId) => rust.removeQueued(runId),
    decide: (request, decision, feedback) => rust.decide(request.chat.thread, request.id, decision, feedback),
    answer: (request, answers) => rust.answer(request.chat.thread, request.id, answers),
    dismissQuestion: (request) => rust.dismissQuestion(request.chat.thread, request.id),
    implement: (request, newChat) => rust.implement(request.id, newChat),
    dismissPlan: async (request) => rust.dismissPlan(request.id),
    answerSecret: (request, values) => rust.answerSecret(request.id, values),
    answerHandoff: (request, place) => rust.answerHandoff(request.id, place?.environmentId ?? null, place?.projectId ?? null),
    act: (notice, action) => rust.act(notice, action),
    setGoal: (action) => rust.setGoal(action),
    stash: (text) => rust.stash(text),
    unstash: (id) => rust.unstash(id),
    dropStashed: (id) => rust.dropStashed(id),
    startSideChat: (text) => rust.startSideChat(text),
    fork: () => rust.fork(),
  };
}
