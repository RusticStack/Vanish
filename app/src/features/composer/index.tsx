// Where the user writes to the agents, and where the agents' requests are answered.
import { computed, cleanup, effect, Keyboard, keyboardFrame, signal, Text, untracked, View, type PasteEvent, type ViewRef } from "nsh";
import { currentWindow } from "nsh/desktop";
import { Live } from "vanish-native";
import { Button, cx, editableFocus, Icon, onPhone, phone, toast } from "../../ui";
import {
  attempt,
  beginDraftEdit,
  chatWidths,
  contextId,
  copyContexts,
  currentChat,
  draft,
  draftCarries,
  draftContexts,
  draftKey,
  endDraftEdit,
  flushDrafts,
  holdMessage,
  navigate,
  provideKeyContext,
  putContext,
  readContexts,
  readDraft,
  readMessage,
  registerCommands,
  registerRegion,
  removeContext,
  runCommand,
  setDraft,
  setting,
  shortcutFor,
  takeOfferedFiles,
  type ChatProps,
  type ChatRef,
} from "../../shell/api";
import { scrollChat } from "../../shell/chat-scroll";
import { chatLink, draggedChats, draggedFile } from "../../shell/composer";
import { clearContexts, moveContexts } from "../../shell/contexts";
import { pathOf } from "../../shell/file-uri";
import { askPlace, openMoved } from "../../shell/moved";
import { setNextModel } from "../../shell/next-model";
import { openAccounts } from "../../shell/project-settings";
import { provideDraftFiles } from "../../shell/unsent";
import { BranchNotice, workspaceChoice } from "../../shell/git";
import { AddSecretDialog, type PastedKey } from "./add-secret";
import { AgentStatus } from "./agent-status";
import { AttachmentStrip } from "./attachments";
import { composing, provideComposing, type Files, type Modes, type ModelSelection, type NewFile, type Notice, type QueuedMessage, type Stashed, type Suggestion, type Target } from "./data";
import { Field, type FieldHandle, type OpenTrigger } from "./field";
import { fixtureComposing, recoverFixture } from "./fixture";
import { AttachButton, MoreMenu, PermissionMenu, PlanSwitch, RoundButton, StopButton, UsageMeter, type OtherMessage } from "./footer";
import { forgetLater, isSentLater } from "./later";
import { deliveryFor, footerStep, LARGE_PASTE, modelRoom, tokenText, tooLong } from "./logic";
import { ModelPicker } from "./model-picker";
import { nativeComposing } from "./native";
import { editKey, outbox, sideChatStarted, type Intent } from "./outbox";
import { PictureDialog } from "./picture";
import { usePromptLinks } from "./prompt-link";
import { questionFlow } from "./question";
import { GoalLine, Notices, Queue } from "./queue";
import { Requests } from "./requests";
import { StashButton } from "./stash";
import { appendDraft, composerState, frontRequest, hasKeys, setSeveralModels, severalModels, takeKeys, typingGate, type Editing } from "./state";
import { Strip } from "./strip";
import { SuggestionList, suggestions } from "./suggestions";
import { TextFileDialog } from "./text-file";

provideComposing(Live.fixtures() ? fixtureComposing : nativeComposing);
if (Live.fixtures()) provideDraftFiles({
  recover: recoverFixture,
  move: (from, to) => {
    fixtureComposing(from).moveTo(to);
    return fixtureComposing(to).attachments().length;
  },
  drop: (at) => fixtureComposing(at).set.attachments.set([]),
});

/** A lost connection is mentioned after this long: most come back sooner. */
const OFFLINE_AFTER = 2_000;

/** The chat that was open last. */
let cameFrom: ChatRef | null = null;

/** Where the contexts of a prompt put aside wait for it. */
const stashKey = (id: string) => `stash/${id}`;

export function Composer(props: ChatProps) {
  const key = computed(() => draftKey(props));
  return <Each of={[key()]} key={(value) => value}>{(value) => <ChatComposer composerKey={value()} embedded={props.embedded ?? false} target={untracked(() => ({ chat: props.chat, server: props.server, projectId: props.projectId }))} />}</Each>;
}

function ChatComposer(props: { composerKey: string; target: Target; embedded: boolean }) {
  const { target, composerKey: key } = props;
  const data = composing(target);
  const state = composerState(key);
  let field: FieldHandle | null = null;
  let card: ViewRef | null = null;
  let afterField: ViewRef | null = null;
  const box = signal<ViewRef | null>(null);
  const width = signal(0);
  const fieldFocused = signal(false);
  const focusField = () => field?.focus();
  /** After a button or a list: on a phone its keyboard comes up only for who presses the text. */
  const backToField = onPhone() ? () => undefined : focusField;

  // What the agent asks.
  const gate = typingGate(untracked(data.requests));
  effect(() => gate.arrived(data.requests()));
  // The list of chats marks what is not sent. Files of an earlier run come a little later.
  let attached = 0;
  effect(() => {
    const now = data.attachments().length;
    if (now !== attached) draftCarries(key, "files", now);
    attached = now;
  });
  const waiting = computed(() => data.requests().filter((request) => !gate.held().has(request.id)));
  const front = computed(() => frontRequest(state, waiting()));
  const question = computed(() => {
    const id = front()?.question ? front()!.id : null;
    if (id === null) return null;
    let last = untracked(front)!;
    // Kept for as long as the question is in front.
    return questionFlow(data, state, () => {
      const now = front();
      if (now?.id === id) last = now;
      return last;
    });
  });
  const approvals = () => waiting().filter((request) => request.approval && request.from === null && !state.answered().has(request.id));

  // The focus follows an answer: to the next request, or back to the text.
  let shown = untracked(front);
  effect(() => {
    const now = front();
    const before = shown;
    shown = now;
    if (!before || now?.id === before.id || untracked(fieldFocused) || !untracked(state.answered).has(before.id)) return;
    queueMicrotask(() => (now ? card?.focus() : backToField()));
  });

  effect(() => {
    const chosen = data.selection();
    if (target.chat) setNextModel(target.chat, chosen && !state.fresh() ? { instance: chosen.instanceId, model: chosen.model } : null);
  });

  // The text: the chat's own draft, the answer of the question in front, or a waiting message.
  const textKey = computed(() => question()?.draftKey() ?? (state.editing() ? editKey(state.editing()!.runId) : key));
  const text = () => draft(textKey());
  /** Its files; null for a question that takes only an option. */
  const files = computed((): Files | null => {
    const flow = question();
    if (flow) return flow.files();
    return state.editing() ? data.filesOf(textKey()) : data;
  });
  effect(() => {
    // The message being edited went out: what was changed stays with the chat's draft.
    const editing = state.editing();
    if (editing === null || state.sending() || data.queue().some((message) => message.runId === editing.runId)) return;
    untracked(() => {
      const slot = editKey(editing.runId);
      const left = draft(slot).trim();
      const changed = left !== editing.before.text.trim() || JSON.stringify(draftContexts(slot)) !== JSON.stringify(editing.before.contexts);
      state.editing.set(null);
      data.closeQueued(editing.runId);
      endDraftEdit(slot);
      if (changed) {
        appendDraft(key, left);
        moveContexts(slot, key);
      } else clearContexts(slot);
      data.filesOf(slot).moveToMessage();
      toast({ type: "info", title: "The message is no longer waiting", description: changed ? "Your edit is in the message field." : undefined });
    });
  });

  const out = outbox({ target, data, state, question, approvals, textKey, files: () => question()?.leaving() ?? files()?.attachments() ?? [] });
  const later = computed(() => isSentLater(key));
  const holds = () => out.held() !== null || later();
  const release = () => {
    out.release();
    untracked(() => !state.sending() && forgetLater(key));
  };
  const menu = suggestions(() => data);
  effect(() => {
    if (data.skillsRead() !== null) untracked(() => void menu.refresh());
  });
  if (!target.chat) effect(() => data.workIn(workspaceChoice(target.server, target.projectId).worktreePath));
  const send = (intent: Intent) => {
    menu.close();
    gate.release();
    out.send(intent);
    if (onPhone()) Keyboard.dismiss();
  };

  // The composer of the page, not of the side chat beside it.
  const main = untracked(currentChat);
  const beside = currentWindow().id === "main" && main !== null && !(main.server === target.chat?.server && main.thread === target.chat.thread);
  const justStarted = beside && sideChatStarted(key);
  // A new chat goes on with the model of the chat it was started from.
  if (target.chat && !beside) cameFrom = target.chat;
  else if (target.chat === null && cameFrom?.server === target.server && !/\S/.test(untracked(() => draft(key)))) data.startLike(cameFrom);

  // An open chat is ready to be written to, or its request to be answered.
  queueMicrotask(() => {
    if (justStarted) return focusField();
    if (beside || untracked(editableFocus)) return;
    if (card && untracked(front)) card.focus();
    else if (target.chat === null) focusField();
    else backToField();
  });

  const attach = async (added: readonly NewFile[]) => {
    const to = untracked(files);
    if (!to) {
      toast({ type: "info", title: "This question takes one of its options only" });
      return false;
    }
    return attempt("Could not attach the file", to.attach(added).then((links) => links && field?.insert(`${links} `)));
  };
  effect(() => {
    const offer = takeOfferedFiles(key);
    if (offer)
      untracked(async () => {
        if ((offer.files.length === 0 || (await attach(offer.files))) && offer.send && !question()) send("send");
      });
  });
  /** Keys within a longer text: private files take their places. */
  const secure = async (pasted: string) => {
    const asText = { label: "Paste it as text", onPress: () => field?.insert(pasted) };
    try {
      const secured = await data.secure(pasted);
      field?.insert(secured);
      toast({ type: "info", title: "The keys are kept out of the chat", description: "This chat's commands can read them from private files for 24 hours." });
    } catch (error) {
      toast({ type: "error", title: "The key was not pasted", description: error instanceof Error ? error.message : String(error), actions: [asText] });
    }
  };
  const onPaste = (paste: PasteEvent, plain: boolean) => {
    if (plain) return false;
    for (const file of paste.tooLarge) toast({ type: "error", title: `${file.name} is too large`, description: "A file can have up to 50 MB." });
    const added: NewFile[] = [...paste.uris.map((uri) => ({ path: pathOf(uri) })), ...paste.files.map((file) => ({ file }))];
    // A program that copies a picture and its text means the text.
    if (added.length > 0 && !(paste.text && paste.uris.length === 0)) {
      void attach(added);
      return true;
    }
    if (!question() && data.hasKey(paste.text)) {
      const key = data.onlyKey(paste.text);
      if (key) addingSecret.set({ ...key, text: paste.text });
      else void secure(paste.text);
      return true;
    }
    const chat = question() ? null : data.pastedChat(paste.text);
    if (chat) {
      field?.insertWord(chat);
      return true;
    }
    if (paste.text.length < LARGE_PASTE || !files()) return false;
    void attach([{ name: "pasted-text.txt", text: paste.text }]);
    return true;
  };

  /** The attached picture over the whole window, or the text of a file in a dialog. */
  const shownFile = signal<string | null>(null);
  const replaceFile = async (id: string, file: NewFile) => {
    const from = untracked(files);
    if (!from) return;
    await from.attach([file]);
    from.detach(id);
  };

  /** The dialog for a secret is open, for the key that was pasted. */
  const addingSecret = signal<PastedKey | "new" | null>(null);
  const addSecret = async (name: string, value: string): Promise<string | null> => {
    try {
      field?.insert(`${await data.storeSecret(name, value)} `);
      return null;
    } catch (error) {
      return error instanceof Error ? error.message : String(error);
    }
  };

  /** What the skill says takes the place of its name, unless the text changed meanwhile. */
  const insertSkill = async (suggestion: Suggestion, trigger: OpenTrigger) => {
    const before = untracked(text);
    const put = (says: string) => {
      if (untracked(text) === before) field?.accept({ ...suggestion, insert: says }, trigger);
    };
    await attempt("Could not insert the skill", data.skillText(suggestion.insert.replace(/^\$/, "")).then(put));
    focusField();
  };

  const choose = (suggestion: Suggestion) => {
    const trigger = untracked(menu.trigger);
    menu.close();
    if (!trigger) return;
    if (trigger.marker === ":") {
      void insertSkill(suggestion, trigger);
      return;
    }
    if (suggestion.action === "fork") {
      // A fast reply can close the editor before it reports the edit.
      const before = untracked(text);
      const word = "/" + trigger.query;
      if (!trigger.atStart || !before.startsWith(word, trigger.start)) return;
      setDraft(untracked(textKey), before.slice(0, trigger.start) + before.slice(trigger.start + word.length));
      void out.fork();
      focusField();
      return;
    }
    field?.accept(suggestion, trigger);
    switch (suggestion.action) {
      case "model":
        runCommand("modelPicker.toggle");
        return;
      case "clear":
        state.fresh.set(true);
        break;
      case "secret":
        addingSecret.set("new");
        return;
      case "limits":
        runCommand("composer.usage");
        return;
    }
    focusField();
  };

  let opening: string | null = null;
  cleanup(() => {
    if (opening !== null) data.closeQueued(opening);
    opening = null;
  });
  const edit = async ({ runId }: QueuedMessage) => {
    if (opening !== null || untracked(state.editing)) return;
    const slot = editKey(runId);
    const before = data.openQueued(runId, slot);
    if (!before) {
      toast({ type: "warning", title: "Could not hold the message for editing", description: "Check whether it is still waiting, then try again." });
      return;
    }
    opening = runId;
    try {
      await Promise.all([readDraft(slot), readContexts(slot)]);
    } catch {
      if (opening !== null) data.closeQueued(runId);
      opening = null;
      return;
    }
    if (opening !== runId) return;
    opening = null;
    if (beginDraftEdit(slot, before.text)) {
      for (const context of before.contexts) putContext(slot, context);
    }
    state.editing.set({ runId, before, selection: before.selection, modes: before.modes });
    queueMicrotask(focusField);
  };
  const leaveEdit = () => {
    const editing = untracked(state.editing);
    state.editing.set(null);
    if (editing) {
      const slot = editKey(editing.runId);
      endDraftEdit(slot);
      clearContexts(slot);
      data.filesOf(slot).clear();
    }
    queueMicrotask(focusField);
    return editing;
  };
  const cancelEdit = () => {
    const editing = leaveEdit();
    if (editing) data.closeQueued(editing.runId);
  };
  /** The model and the modes of the message that is edited. */
  const changeEdited = async (change: Partial<Editing>) => state.editing.update((editing) => editing && { ...editing, ...change });
  const editedModel = {
    selection: () => state.editing()?.selection ?? null,
    setSelection: (selection: ModelSelection) => changeEdited({ selection }),
  };
  const changeModes = (change: Partial<Modes>) => {
    const modes = untracked(state.editing)?.modes;
    return changeEdited(modes ? { modes: { ...modes, ...change } } : {});
  };
  const editedModes: OtherMessage = {
    selection: editedModel.selection,
    runtimeMode: () => state.editing()?.modes?.runtimeMode ?? data.runtimeMode(),
    interactionMode: () => state.editing()?.modes?.interactionMode ?? data.interactionMode(),
    setRuntimeMode: (runtimeMode) => changeModes({ runtimeMode }),
    setInteractionMode: (interactionMode) => changeModes({ interactionMode }),
  };
  /** Null where the buttons are for the chat. */
  const otherModes = () => (state.editing()?.modes ? editedModes : null);

  const canStash = computed(() => !question() && (/\S/.test(text()) || (files()?.attachments().length ?? 0) > 0));
  const stash = async () => {
    const from = untracked(textKey);
    const editing = untracked(state.editing);
    const leaving = `stash/${from}`;
    let text = "";
    try {
      await Promise.all([readDraft(from), readContexts(from), readContexts(leaving)]);
      if (from !== untracked(textKey)) return;
      text = untracked(() => draft(from));
      setDraft(from, "");
      moveContexts(from, leaving);
      moveContexts(leaving, stashKey((await data.stash(text, editing && from)) ?? ""));
      if (editing) {
        leaveEdit();
        await attempt("Could not take the message out of the queue", data.removeQueued(editing.runId));
        data.closeQueued(editing.runId);
      }
    } catch (error) {
      toast({ type: "error", title: "Could not put the prompt aside", description: error instanceof Error ? error.message : String(error) });
      moveContexts(leaving, from);
      appendDraft(from, text);
    }
    focusField();
  };
  const unstash = async (entry: Stashed) => {
    const back = async () => {
      const release = holdMessage(key);
      try {
        const source = stashKey(entry.id);
        await Promise.all([readMessage(target), readContexts(source)]);
        const before = untracked(() => draft(key));
        const { text, missing, files, generation } = await data.unstash(entry.id, before);
        if (untracked(() => draft(key)) !== before) throw new Error("The draft changed. Take the prompt back again to finish restoring it.");
        const retire = copyContexts(source, key);
        draftCarries(key, "files", files);
        if (text) appendDraft(key, text);
        const saved = untracked(() => draft(key));
        const contexts = untracked(() => draftContexts(key));
        if (!(await flushDrafts()) || saved !== untracked(() => draft(key)) || contexts !== untracked(() => draftContexts(key))) {
          throw new Error("The draft changed or could not be saved. Take the prompt back again to finish restoring it.");
        }
        await data.finishUnstash(entry.id, generation);
        retire();
        if (missing.length) toast({ type: "warning", title: "Some original files are missing", description: missing.join(", "), timeout: 0 });
      } finally {
        release();
      }
    };
    await attempt("Could not take the prompt back", back());
    queueMicrotask(() => {
      focusField();
      field?.toEnd();
    });
  };

  // What to know before sending.
  const offline = signal(false);
  effect(() => {
    if (data.connected()) {
      if (untracked(offline)) offline.set(false);
      return;
    }
    const timer = setTimeout(() => offline.set(true), OFFLINE_AFTER);
    cleanup(() => clearTimeout(timer));
  });
  const length = computed(() => (question() ? null : tooLong(text().trim().length)));
  const notices = (): Notice[] => {
    const own: Notice[] = [];
    const add = (id: string, title: string, detail: string | null, action?: string) =>
      own.push({ id, tone: "info", title, detail, actions: action ? [{ id, label: action }] : [], dismissible: false });
    if (offline() && !later()) {
      const at = data.server();
      own.push({
        id: "offline",
        tone: at.givenUp ? "error" : "warning",
        title: at.givenUp ? `${at.label} is offline` : `${at.label} is reconnecting`,
        detail: [at.reason?.replace(/\.?$/, "."), "What you type is kept."].filter(Boolean).join(" "),
        actions: [...(at.remote ? [{ id: "disconnect", label: "Disconnect" }] : []), { id: "reconnect", label: at.givenUp ? "Reconnect" : "Retry now" }],
        dismissible: false,
      });
    }
    if (question()) {
      if (out.held()) add("held", "Answered once the files are uploaded", null, "Cancel");
      return own;
    }
    if (state.editing()) add("editing", "Editing a waiting message", null, "Cancel");
    if (state.fresh()) add("fresh", "Your next message starts a fresh session", "The agent will not see earlier messages.", "Keep the session");
    if (later() && (!state.sending() || data.connected())) add("held", "Sent once your computer is back", "It goes out while Vanish is open.", "Cancel");
    else if (out.held()) add("held", "Sending once the files are uploaded", null, "Cancel");
    return [...data.notices(), ...own];
  };
  const act = (notice: Notice, action: string | null) => {
    if (notice.id === "editing") cancelEdit();
    else if (notice.id === "fresh") {
      release();
      state.fresh.set(false);
    } else if (notice.id === "held") release();
    else if (action === "reconnect") data.reconnect();
    else if (action === "disconnect") void attempt("Could not disconnect", data.disconnect()).then((done) => done && navigate({ name: "home" }));
    else if (action === "set-up") openAccounts(target.server);
    else if (action === "move-again" && target.chat) askPlace(target.chat);
    else if (action === "open-moved" && target.chat) void attempt("Could not open the thread", openMoved(target.chat));
    else void attempt("That did not work", data.act(notice.id, action));
  };

  // The button at the end.
  const running = () => data.turn().phase !== "idle";
  const stopping = () => data.turn().phase === "stopping" && !data.turn().stopTimedOut;
  const hasContent = computed(() => (state.editing() ? /\S/.test(text()) || files()!.attachments().length > 0 || draftContexts(textKey()).length > 0 : out.hasContent()));
  const refuses = computed(() => approvals().length > 0 && /\S/.test(draft(key)));
  const offersCompaction = () => data.compaction() !== null && !state.editing() && !question() && !state.fresh() && !running();
  const asking = () => front() !== undefined;
  const hint = () => {
    const asked = front();
    if (asked?.plan && data.interactionMode() === "plan") return "Say what to change in the plan";
    if (approvals().length === 0) return "Ask anything. @ files, $ skills, / commands";
    return approvals()[0]!.approval!.supportsFeedback ? "Decline and say what to do instead" : "Decline and send a message instead";
  };
  /** The lines above the text have no room for all they tell. */
  const narrow = () => width() > 0 && width() < 480;
  /** The room that the buttons take which stand there only for now. */
  const guests = (stop: boolean) => (stop ? (onPhone() ? 48 : 36) : 0) + (offersCompaction() ? 32 : 0) + (data.stashed().length > 0 ? 44 : 0);
  // As if Stop and the button that sends were both there: typing moves nothing.
  const step = computed(() => (width() === 0 ? 0 : footerStep(width() - guests(running()), onPhone())));
  const button = computed((): { icon: Parameters<typeof RoundButton>[0]["icon"]; label: string; hint: string; disabled: boolean } | null => {
    const flow = question();
    if (flow) return { icon: flow.last() ? "check" : "arrow-right", label: flow.last() ? (flow.count() > 1 ? "Submit answers" : "Submit answer") : "Next question", hint: flow.last() ? "Send the answer" : "Next question", disabled: !flow.complete() || state.answered().has(front()!.id) || !data.connected() };
    if (state.editing()) return { icon: "check", label: "Save the waiting message", hint: length() ?? "Save", disabled: !hasContent() || length() !== null };
    if (!hasContent()) {
      if (running()) return null;
      if (data.turn().canResume) return { icon: "play", label: "Resume", hint: "Go on where the agent stopped", disabled: !data.connected() };
    }
    const why = data.blocked() ?? length();
    const disabled = !hasContent() || why !== null;
    if (refuses()) {
      const reason = approvals()[0]!.approval!.supportsFeedback;
      return { icon: "arrow-up", label: reason ? "Decline with this reason" : "Decline and send", hint: !data.connected() ? "Reconnect to decline this request" : reason ? "Declines the request and tells the agent why" : "Declines the request and sends your message", disabled: disabled || !data.connected() };
    }
    if (!running()) return { icon: "arrow-up", label: out.compacts() ? "Compact and send" : "Send", hint: why ?? (out.compacts() ? `Summarizes ${tokenText(data.compaction()!)} tokens of history, then sends` : "Send"), disabled };
    const delivery = deliveryFor(data.turn(), data.followUp(), false);
    if (delivery === "queue") return { icon: "list-plus", label: "Queue message", hint: why ?? (data.turn().canSteer ? "Send after this turn. Ctrl-click sends it into the running turn." : "Send after this turn"), disabled };
    return { icon: "corner-up-right", label: "Steer", hint: why ?? "Send into the running turn. Ctrl-click sends it after the turn.", disabled };
  });

  /** Enter makes a new line, and Ctrl+Enter sends. */
  const mustModify = computed(() => setting("sendShortcut") === "mod-enter" || (setting("sendShortcut") === "mod-enter-multiline" && text().includes("\n")));
  const useKeys = takeKeys(data, !beside || justStarted);
  const mine = hasKeys(data);
  provideKeyContext("composerFocus", fieldFocused, mine);
  provideKeyContext("composerEmpty", () => fieldFocused() && !question() && !state.editing() && !out.hasContent(), mine);
  provideKeyContext("turnRunning", running, mine);
  provideKeyContext("draftThreadRoute", () => fieldFocused() && target.chat === null, mine);
  provideKeyContext("composerRequiresModifier", mustModify, mine);
  effect(() => {
    if (!mine()) return;
    registerRegion("composer", (typed) => {
      focusField();
      if (typed === "paste") field?.paste();
      else if (typed) field?.insert(typed.text);
    }, fieldFocused);
  });
  const stop = () => {
    if (!untracked(stopping)) void attempt("Could not stop the agent", data.stop());
  };
  registerCommands([
    { id: "thread.stop", title: "Stop the agent", icon: "circle-stop", enabled: () => running() && !stopping(), run: stop },
    { id: "composer.sendAlternate", enabled: hasContent, run: () => send("alternate") },
    { id: "composer.sendBackground", enabled: () => target.chat === null && hasContent(), run: () => send("background") },
    { id: "composer.sendAndNewThread", enabled: hasContent, run: () => send("new") },
    { id: "composer.sendAndNextThread", enabled: hasContent, run: () => send("next") },
    { id: "thread.steerQueuedMessage", title: "Send the first waiting message now", icon: "arrow-up", enabled: () => data.queue().length > 0, run: () => {
      const first = data.queue().find((message) => message.held === null && !message.saving);
      if (first) void attempt("Could not send the message", data.sendQueued(first.runId));
    } },
    { id: "thread.editQueuedMessage", title: "Edit the last waiting message", icon: "pencil", enabled: () => data.queue().length > 0 && !question() && !state.editing(), run: () => edit(data.queue().at(-1)!) },
    // In the empty field it brings back what was put aside last.
    { id: "composer.stash", title: "Put the prompt aside", icon: "bookmark", enabled: () => canStash() || (!question() && !state.editing() && data.stashed().length > 0), run: () => void (canStash() ? stash() : unstash(data.stashed()[0]!)) },
    { id: "composer.focus", title: "Write a message", icon: "square-pen", run: focusField },
  ], mine);
  usePromptLinks({ key, target, data, text, mine });
  // A side chat has none of its own.
  if (target.chat && !beside)
    registerCommands([{ id: "composer.sideChat", title: "Start a side chat", icon: "messages-square", enabled: data.started, run: () => void out.sideChat("") }]);

  // A phone without a keyboard on the screen has a real one, whose Enter sends as on a computer.
  const newLineOnEnter = () => (onPhone() ? keyboardFrame().height > 0 : mustModify());
  const onEnter = () => {
    if (untracked(holds)) return;
    send("send");
  };

  // Its agent reads a dropped chat by the link, which reaches only chats of its own server.
  const droppable = (value: unknown) => {
    const dropped = draggedChats(value).filter(({ chat }) => chat.server === target.server && chat.thread !== target.chat?.thread);
    return dropped.length > 0 && untracked(() => question()?.question().allowCustomAnswer ?? true) ? dropped : null;
  };
  /** A row of the file tree, for a message and not for an answer. */
  const droppedFile = (value: unknown) => (untracked(question) ? null : draggedFile(value));
  const carriedOver = signal(false);

  return (
    <View
      class={cx("items-center px-3", onPhone() ? "pb-2" : "pb-4", !props.embedded && "sm:px-12")}
      onFileDrop={(event) => {
        const files: NewFile[] = event.uris.map((uri) => ({ path: pathOf(uri) }));
        if (files.length > 0) void attach(files);
        else if (event.links.length > 0) field?.insert(event.links.join(" "));
        focusField();
      }}
      canDrop={(value: unknown) => droppable(value) !== null || droppedFile(value) !== null}
      onDragOver={() => carriedOver.set(true)}
      onDragLeave={() => carriedOver.set(false)}
      onDrop={(event: { value: unknown }) => {
        carriedOver.set(false);
        const dropped = droppable(event.value);
        const path = droppedFile(event.value);
        if (dropped) field?.insertWord(dropped.map(({ chat, title }) => chatLink(chat, title)).join(" "));
        else if (path) putContext(untracked(textKey), { id: contextId(), kind: "mention", label: path.split("/").at(-1) || path, path });
        focusField();
      }}
      onFocusIn={useKeys}
      testID="composer"
    >
      <View class={cx("w-full", chatWidths[setting("chatWidth")])}>
        <Notices notices={notices()} onAct={act} />
        <If when={!question() && !waiting().length ? data.agent() : null}>
          {(agent) => <AgentStatus line={agent()} data={data} />}
        </If>
        <If when={!question()}>
          <GoalLine data={data} brief={narrow()} />
          <Queue data={data} server={target.server} editing={state.editing()?.runId ?? null} brief={narrow()} onEdit={edit} />
        </If>
        <Requests data={data} state={state} requests={waiting()} fieldFocused={fieldFocused()} onCard={(made) => (card = made)} />
        <If when={target.chat}>{(chat) => <BranchNotice chat={chat()} typed={hasContent()} />}</If>
        <View
          ref={(made: ViewRef) => box.set(made)}
          onLayout={(event) => width.set(event.bounds.size.width)}
          class={cx("rounded-2xl border bg-card", carriedOver() ? "border-primary" : fieldFocused() ? "border-ring/50" : "border-border")}
        >
          <If when={files()}>
            {(shown) => (
              <AttachmentStrip
                attachments={shown().attachments()}
                contexts={question() ? [] : draftContexts(textKey())}
                onOpen={shownFile.set}
                onRemove={(id) => shown().detach(id)}
                onRetry={(id) => shown().retryAttachment(id)}
                onRemoveContext={(id) => removeContext(textKey(), id)}
              />
            )}
          </If>
          <Each of={[textKey()]} key={(value) => value}>
            {(value) => (
              <Field
                textKey={value()}
                ref={(made) => {
                  // The text of another key takes over with the focus.
                  field = made;
                  if (untracked(fieldFocused)) queueMicrotask(made.focus);
                  return () => {
                    if (field === made) field = null;
                  };
                }}
                placeholder={question()?.placeholder() ?? hint()}
                accessibilityLabel={question() ? "Your answer" : "Message"}
                readOnly={question() !== null && !question()!.question().allowCustomAnswer}
                requiresModifier={newLineOnEnter()}
                rich={setting("composerRichTextEnabled")}
                offered={state.editing() || asking() ? null : data.nextPrompt()}
                onDismissOffered={data.dismissNextPrompt}
                literal={question() !== null}
                menuOpen={menu.choosing()}
                onMenuKey={(pressed) => {
                  if (pressed === "up" || pressed === "down") menu.move(pressed === "up" ? -1 : 1);
                  else if (pressed === "accept") {
                    const chosen = untracked(menu.found)[untracked(menu.at)];
                    if (chosen && !chosen.disabled) choose(chosen);
                  } else menu.close();
                }}
                onTrigger={(trigger) => void menu.ask(trigger)}
                onTyped={(typed) => {
                  gate.typed();
                  release();
                  question()?.typed(typed);
                }}
                onEnter={onEnter}
                onScrollChat={(to) => scrollChat(target.chat, to)}
                onLeave={(step) => {
                  if (step === 1) afterField?.focus();
                  else if (card) card.focus();
                  else runCommand("workspace.focusPrevious");
                }}
                onPaste={onPaste}
                recall={(steps) => (untracked(textKey) === key ? data.history(steps) : Promise.resolve(null))}
                onFocus={() => fieldFocused.set(true)}
                onBlur={() => {
                  fieldFocused.set(false);
                  gate.release();
                }}
              />
            )}
          </Each>
          <If when={length() ?? (target.chat ? null : data.blocked())}>
            <View class="flex-row items-center gap-1.5 px-4 pt-1" role="alert">
              <Icon name="circle-alert" size="sm" tone="destructive" />
              <Text class="min-w-0 flex-1 text-xs text-destructive-foreground">{length() ?? data.blocked()}</Text>
            </View>
          </If>
          <View class={cx("min-h-11 flex-row items-center px-2 pb-2 pt-1", !onPhone() && "gap-1")}>
            <If when={files()}>
              <AttachButton data={data} ref={(view) => (afterField = view)} onFiles={attach} onSecret={question() ? null : () => addingSecret.set("new")} onClosed={backToField} />
            </If>
            <If when={!question()}>
              <If
                when={step() < 3}
                else={<MoreMenu data={data} message={otherModes()} plan={severalModels(target).length === 0} permissions={target.chat !== null} usage={step() === 4} onClosed={backToField} />}
              >
                <If when={severalModels(target).length === 0}><PlanSwitch data={data} message={otherModes()} words={step() === 0 && !onPhone()} /></If>
              </If>
              <StashButton data={data} onTake={(entry) => void unstash(entry)} onDrop={(entry) => clearContexts(stashKey(entry.id))} onClosed={backToField} />
            </If>
            <If when={(question()?.index() ?? 0) > 0}>
              <Button variant="ghost-muted" size="sm" icon="arrow-left" label="Previous" accessibilityLabel="Previous question" onPress={() => question()?.back()} />
            </If>
            <View class="min-w-0 flex-1" />
            <If when={!question()}>
              <If when={step() < 4}><UsageMeter data={data} words={step() === 0 && !onPhone()} /></If>
              <View class="min-w-0 shrink">
                <ModelPicker data={data} words={step() < 2} room={modelRoom(width(), step(), guests(running()), onPhone())} message={state.editing() ? editedModel : null} several={target.chat === null && target.projectId !== null ? { models: () => severalModels(target), set: (models) => setSeveralModels(target, models) } : null} onClosed={backToField} />
              </View>
              <If when={target.chat !== null && step() < 3}><PermissionMenu data={data} message={otherModes()} size="sm" words={step() === 0 && !onPhone() && (otherModes() ?? data).runtimeMode() !== "full-access"} onClosed={backToField} /></If>
            </If>
            <If when={offersCompaction()}>
              <Button
                variant="ghost-muted"
                size={step() === 0 ? "sm" : "icon-sm"}
                icon="minimize-2"
                label={step() === 0 ? `${state.keepHistory() ? "Keep" : "Compact"} ${tokenText(data.compaction() ?? 0)}` : undefined}
                selected={!state.keepHistory()}
                accessibilityLabel={`Compact ${tokenText(data.compaction() ?? 0)} tokens of history before sending`}
                hint={state.keepHistory() ? "The next message sends the whole history. Press to summarize it first." : "The next message summarizes the history first, which uses less of your limit. Press to keep all of it."}
                onPress={() => state.keepHistory.update((on) => !on)}
              />
            </If>
            <If when={running()}>
              <StopButton stopping={stopping()} disabled={stopping() || !data.connected()} onPress={stop} />
            </If>
            <If when={question() ? button() : null}>
              {(shown) => (
                <Button
                  variant="default"
                  size="sm"
                  class={phone("ml-2")}
                  label={state.answered().has(front()?.id ?? "") ? "Submitting…" : shown().label}
                  hint={shown().disabled ? undefined : shown().hint}
                  disabled={shown().disabled}
                  onPress={() => {
                    send("send");
                    backToField();
                  }}
                />
              )}
            </If>
            <If when={question() ? null : button()}>
              {(shown) => (
                <View class={running() ? phone("ml-2") : undefined}>
                  <RoundButton
                    icon={shown().icon}
                    label={shown().label}
                    hint={shown().hint}
                    keys={running() ? shortcutFor("composer.sendAlternate") : undefined}
                    disabled={shown().disabled || holds()}
                    busy={holds() || (state.sending() && !hasContent())}
                    onPress={(modified) => {
                      send(modified ? (target.chat === null ? "background" : "alternate") : "send");
                      backToField();
                    }}
                  />
                </View>
              )}
            </If>
          </View>
        </View>
        <If when={target.chat === null || (setting("persistComposerContextStrip") && !props.embedded)}>
          <Strip target={target} data={data} several={severalModels(target).length > 0} words={step() < 2} onClosed={backToField} />
        </If>
      </View>
      <PictureDialog
        files={files()?.attachments() ?? []}
        shown={shownFile()}
        onShow={(id) => {
          shownFile.set(id);
          if (id === null) backToField();
        }}
        onReplace={replaceFile}
      />
      <TextFileDialog
        file={files()?.attachments().find((file) => file.id === shownFile() && file.text) ?? null}
        read={(id) => untracked(files)!.fileText(id)}
        onClose={() => {
          shownFile.set(null);
          backToField();
        }}
      />
      <AddSecretDialog
        secret={addingSecret()}
        onAdd={addSecret}
        onPlain={(plain) => field?.insert(plain)}
        onClose={() => {
          addingSecret.set(null);
          queueMicrotask(focusField);
        }}
      />
      <SuggestionList suggestions={menu} anchor={box()} width={width()} onChoose={choose} />
    </View>
  );
}
