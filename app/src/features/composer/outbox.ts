// Sending: every way a message leaves the field, and what happens when it does not arrive.
import { batch, cleanup, computed, effect, signal, untracked } from "nsh";
import { onPhone, toast } from "../../ui";
import {
  attempt, clearContexts, currentChat, draft, draftContexts, draftKey, endDraftEdit, findProject, flushDrafts, holdMessage, navigate, openSurface,
  readMessage, restoreContexts, restoreDraft, runCommand, sameChat, savedMessage, setDraft,
} from "../../shell/api";
import { draftGroup, setDraftGroup } from "../../shell/draft-group";
import { approveWorktreeCommands, clearWorkspaceChoice, keepRepositories, workspaceChoice } from "../../shell/git";
import { nextNewChat } from "../../shell/new-chat";
import type { AgentRequest, Attachment, Composing, ModelSelection, Outgoing, Target } from "./data";
import { forgetLater, readLater, sendLater, waitingAt } from "./later";
import { deliveryFor, tooLong } from "./logic";
import type { QuestionFlow } from "./question";
import { answerOnce, setSeveralModels, severalModels, type ComposerState, type Editing } from "./state";

/**
 * How it is sent: `alternate` steers where Enter queues and the reverse, `background` starts
 * a new chat without opening it, `new` and `next` go on to another chat.
 */
export type Intent = "send" | "alternate" | "background" | "new" | "next";

export const editKey = (runId: string) => `edit/${runId}`;

const errorText = (error: unknown) => (error instanceof Error ? error.message : String(error));

let started: string | null = null;
/** Whether a side chat was started here just now: its composer takes the focus, once. */
export function sideChatStarted(key: string) {
  const now = started === key;
  if (now) started = null;
  return now;
}

export function outbox(options: {
  target: Target;
  data: Composing;
  state: ComposerState;
  /** The question in front, whose answer the field holds. */
  question: () => QuestionFlow | null;
  /** The approvals of this chat on screen. */
  approvals: () => readonly AgentRequest[];
  /** The draft in the field. */
  textKey: () => string;
  /** The files that go out next. */
  files: () => readonly Attachment[];
}) {
  const { target, data, state } = options;
  const { key } = state;
  /** Waits for the files of a text; not while the field holds another one. */
  const waiting = signal<{ intent: Intent; text: string } | null>(null);
  const held = computed(() => (waiting()?.text === options.textKey() ? waiting()!.intent : null));
  const release = () => untracked(held) !== null && waiting.set(null);

  let shown = true;
  cleanup(() => (shown = false));
  const ready = signal(false);
  let reading = false;
  const restore = async () => {
    if (reading) return;
    reading = true;
    try {
      const [pending] = await Promise.all([readMessage(target), readLater()]);
      if (pending) {
        const confirmed = !pending.deferred || waitingAt(key)?.id === pending.id;
        if (pending.arrived || pending.missingFiles) forgetLater(key);
        if (confirmed && !pending.arrived) {
          if (pending.freshContext && untracked(() => draft(key)).trim() === pending.text) state.fresh.set(true);
          if (pending.models.length && !untracked(() => severalModels(target)).length) setSeveralModels(target, pending.models);
        }
      }
      ready.set(true);
    } catch (error) {
      toast({ type: "error", title: "Could not load the saved draft", description: errorText(error), actions: [{ label: "Retry", onPress: () => void restore() }] });
    } finally {
      reading = false;
    }
  };
  void restore();
  const compacts = () => data.compaction() !== null && !state.keepHistory() && !state.fresh();
  // Asked by every shortcut: it may change only when its answer does, not with every key.
  const hasContent = computed(() => /\S/.test(draft(key)) || data.attachments().length > 0 || draftContexts(key).some((context) => context.kind !== "response"));
  const uploading = () => options.files().some((file) => file.state === "preparing" || file.state === "uploading");
  const failed = () => options.files().some((file) => file.state === "failed");
  /** Whether it goes out later, or not before the user did something about its files. */
  const waitsForFiles = (intent: Intent) => {
    if (failed()) toast({ type: "error", title: "An upload failed", description: "Try it again or remove it, then send." });
    else if (uploading()) waiting.set({ intent, text: options.textKey() });
    else return false;
    return true;
  };

  const unchanged = ({ text, contexts, attachments }: Outgoing) => {
    const now = untracked(() => draftContexts(key));
    const files = untracked(data.attachments);
    return text === untracked(() => draft(key)).trim()
      && contexts.length === now.length && contexts.every((item, index) => item === now[index])
      && attachments.length === files.length && attachments.every((id, index) => files[index]?.id === id);
  };
  const giveBack = async (id: string, message: Outgoing, error: unknown) => {
    batch(() => {
      restoreDraft(key, message.text);
      restoreContexts(key, message.contexts);
    });
    await savedMessage(target, id);
    if (onPhone() && !untracked(data.connected) && unchanged(message)) {
      return sendLater({ key, target, id });
    }
    forgetLater(key);
    toast({ type: "error", title: "Message not sent", description: errorText(error) });
  };

  const goOn = (intent: Intent, chat: { server: string; thread: string }) => {
    const open = { label: "Open", onPress: () => navigate({ name: "chat", chat }) };
    if (intent === "background" && target.chat) {
      // Sent later, from wherever the user is by now.
      if (!sameChat(untracked(currentChat), chat)) toast({ type: "success", title: "Message sent", actions: [open] });
      return;
    }
    // Somebody who went on to another chat meanwhile stays there.
    if (intent === "background" || (target.chat === null && !shown)) {
      toast({ type: "success", title: "Started in background", actions: [open] });
    } else if (target.chat === null) navigate({ name: "chat", chat });
    if (!shown) return;
    if (intent === "new") navigate({ name: "draft", server: target.server, projectId: findProject(target.server, target.projectId)?.id ?? null });
    if (intent === "next") runCommand("thread.next");
  };

  /** One chat for each model, side by side. Those that did not get it stay chosen. */
  const deliverToModels = async (id: string, models: readonly ModelSelection[]) => {
    const problems = await data.sendToModels(id);
    const left = models.filter((_, index) => problems[index] !== null);
    const started = models.length - left.length;
    batch(() => {
      setSeveralModels(target, left);
      if (left.length > 0) return;
      clearWorkspaceChoice(target.server, target.projectId);
      setDraftGroup(key, null);
    });
    if (started > 0) toast({ type: "success", title: `Started ${started} ${started === 1 ? "chat" : "chats"} in background` });
    if (left.length > 0) throw new Error(`${left.map((item) => item.model).join(", ")}: ${problems.find((problem) => problem !== null)}`);
  };

  /** The user is asked about the project's commands. */
  const asking = signal(false);
  const deliver = async (intent: Intent, deferred: boolean, resume: string | null = null) => {
    const written = () => untracked(() => draft(key)).trim();
    const text = written();
    const { projectId } = target;
    const models = untracked(() => severalModels(target));
    if (!deferred && !target.chat && projectId !== null && (models.length > 0 || workspaceChoice(target.server, projectId).mode === "worktree")) {
      // A project's own commands for new worktrees run only after the user agreed to them.
      if (untracked(asking)) return;
      asking.set(true);
      const agreed = await approveWorktreeCommands(target.server, projectId).catch((error: unknown) => {
        asking.set(false);
        throw error;
      });
      if (!agreed || written() !== text) {
        batch(() => {
          forgetLater(key);
          asking.set(false);
        });
        if (!agreed) return;
        toast({ type: "info", title: "Your message changed meanwhile", description: "Look it over and send it again." });
        return;
      }
    }
    const contexts = untracked(() => draftContexts(key));
    const waited = waitingAt(key);
    const revision = untracked(() => draft(key));
    const workspace = target.chat ? null : workspaceChoice(target.server, target.projectId);
    const message: Outgoing = {
      resume,
      text,
      attachments: data.attachments().map((file) => file.id),
      selection: data.selection(),
      runtimeMode: data.runtimeMode(),
      interactionMode: models.length ? "default" : data.interactionMode(),
      wasAway: deferred && data.blocked() === null,
      delivery: deliveryFor(data.turn(), data.followUp(), intent === "alternate"),
      freshContext: state.fresh(),
      compactFirst: compacts() && !/^\/compact(\s|$)/i.test(text),
      contexts,
      workspace: workspace && models.length ? { ...workspace, mode: "worktree" } : workspace,
      group: target.chat ? null : draftGroup(key),
    };
    let done: (() => void) | undefined;
    let id = "";
    let retired = false;
    state.sending.set(true);
    asking.set(false);
    try {
      done = holdMessage(key);
      if (deferred && !(await flushDrafts())) throw new Error("The changes to your draft could not be saved.");
      id = await data.stage(message, models, deferred);
      if (revision !== untracked(() => draft(key)) || !unchanged(message) || waited !== waitingAt(key)
          || (resume !== null && waited?.id !== resume) || message.freshContext !== untracked(state.fresh)) {
        await savedMessage(target, id);
        throw new Error("Your draft changed while it was being saved. Check it and send again.");
      }
      if (deferred) {
        await sendLater({ key, target, id });
        if (!unchanged(message) || message.freshContext !== untracked(state.fresh)) forgetLater(key);
        return;
      }
      batch(() => {
        setDraft(key, "");
        clearContexts(key);
        state.fresh.set(false);
      });
      retired = true;
      if (!(await flushDrafts())) throw new Error("The changes to your draft could not be saved.");
      if (models.length > 0) {
        await deliverToModels(id, models);
        forgetLater(key);
        return;
      }
      const chat = await data.send(id);
      // At once: the panels beside the unsent chat are those of the sent one.
      batch(() => {
        forgetLater(key);
        if (target.chat === null) {
          clearWorkspaceChoice(target.server, target.projectId);
          keepRepositories(target.projectId, chat);
          setDraftGroup(key, null);
          nextNewChat(target);
        }
        goOn(intent, chat);
      });
    } catch (error) {
      if (retired && message.freshContext) state.fresh.set(true);
      if (retired) await giveBack(id, message, error);
      else {
        forgetLater(key);
        await flushDrafts();
        if (resume !== null) toast({ type: "warning", title: "Check the changed draft before sending it again", description: errorText(error) });
        else toast({ type: "error", title: "Message not sent", description: errorText(error) });
      }
    } finally {
      done?.();
      state.sending.set(false);
    }
  };

  /** A message while approvals wait answers them: as the reason of a refusal, or in place of it. */
  const refuse = async (approvals: readonly AgentRequest[], text: string): Promise<boolean> => {
    const first = approvals[0]!;
    if (first.approval!.supportsFeedback) {
      if (await answerOnce(state, first, () => data.decide(first, "decline", text)) && untracked(() => draft(key)).trim() === text) setDraft(key, "");
      return true;
    }
    for (const approval of approvals) if (!(await answerOnce(state, approval, () => data.decide(approval, "decline", null)))) return true;
    return untracked(() => draft(key)).trim() !== text;
  };

  let startingSide = false;
  /** Opens a side chat, with a first message or empty. Resolves to whether it started. */
  const sideChat = async (text: string) => {
    if (startingSide) return false;
    startingSide = true;
    try {
      const chat = await data.startSideChat(text);
      started = draftKey({ ...target, chat });
      openSurface("thread", { chat });
      return true;
    } catch (error) {
      toast({ type: "error", title: "Side chat not started", description: errorText(error) });
      return false;
    } finally {
      startingSide = false;
    }
  };

  let forking = false;
  const fork = async (command?: string) => {
    if (forking) return;
    forking = true;
    try {
      const chat = await data.fork();
      // The suggestion already removed just its own word.
      if (command !== undefined && untracked(() => draft(key)) === command) setDraft(key, "");
      navigate({ name: "chat", chat });
    } catch (error) {
      toast({ type: "error", title: "Could not fork the chat", description: errorText(error) });
    } finally {
      forking = false;
    }
  };

  const saveEdit = async ({ runId, before, selection, modes }: Editing, intent: Intent) => {
    const slot = editKey(runId);
    const revision = untracked(() => draft(slot));
    const text = revision.trim();
    const files = data.filesOf(slot);
    const submitted = files.editFileIds();
    if (!submitted) {
      toast({ type: "info", title: "Wait for the attachments to finish loading, then save again" });
      return;
    }
    const contexts = untracked(() => draftContexts(slot));
    if (tooLong(text.length) !== null || (!text && contexts.length === 0 && submitted.length === 0)) return;
    state.sending.set(true);
    try {
      await data.editQueued(runId, slot, { text, contexts, selection: selection === before.selection ? null : selection, modes: modes === before.modes ? null : modes });
      const editing = untracked(state.editing);
      if (editing?.before !== before || editing.runId !== runId) return;
      const current = files.editFileIds();
      if (revision !== untracked(() => draft(slot)) || contexts !== untracked(() => draftContexts(slot)) ||
          editing.selection !== selection || editing.modes !== modes ||
          !current || current.length !== submitted.length || current.some((id, i) => id !== submitted[i])) {
        state.editing.set({ ...editing, before: { text, contexts, selection, modes } });
        toast({ type: "info", title: "Your newer edits are still in the field", description: "Save again to include them." });
        return;
      }
      batch(() => {
        state.editing.set(null);
        data.closeQueued(runId);
        files.clear();
        endDraftEdit(slot);
        clearContexts(slot);
      });
      if (intent === "alternate") await data.sendQueued(runId);
    } catch (error) {
      toast({ type: "error", title: "Could not save the waiting message", description: errorText(error) });
    } finally {
      state.sending.set(false);
    }
  };

  const send = (intent: Intent, resume: string | null = null): void =>
    untracked(() => {
      release();
      const question = resume === null ? options.question() : null;
      if (question) {
        if (question.complete() && !waitsForFiles(intent)) question.forward();
        return;
      }
      const editing = resume === null ? state.editing() : null;
      if (editing) {
        if (!state.sending() && !waitsForFiles(intent)) void saveEdit(editing, intent);
        return;
      }
      const text = draft(key).trim();
      if (!ready()) {
        void restore();
        toast({ type: "info", title: "Still reading this draft", description: "Check the draft once it loads, then send again." });
        return;
      }
      if (state.sending()) {
        toast({ type: "info", title: "Still sending your previous message", description: "Send again once it is through." });
        return;
      }
      if (!data.connected()) {
        if (text && options.approvals().length) {
          forgetLater(key);
          toast({ type: "warning", title: "Not connected: request not declined", description: "Your reason is kept. Review the request when the computer is back." });
          return;
        }
        if (target.chat && /^\/clear$/i.test(text)) {
          batch(() => {
            forgetLater(key);
            state.fresh.set(true);
            setDraft(key, "");
          });
          return;
        }
        // A phone is away often, and is put back into the pocket after sending.
        if (onPhone() && hasContent() && tooLong(text.length) === null && !(target.chat && /^\/(side|btw|fork)(\s|$)/i.test(text))) {
          return void deliver(intent, true);
        }
        toast({ type: "warning", title: "Not connected: message not sent", description: "Your text is kept. Send it again once the server is back." });
        return;
      }
      if (!hasContent()) {
        const waiting = data.queue().find((message) => message.held === null && !message.saving);
        if ((intent === "alternate" || intent === "next") && waiting) void attempt("Could not send the message", data.sendQueued(waiting.runId));
        else if (intent === "send" && data.turn().canResume) void attempt("Could not go on", data.resume());
        return;
      }
      if (data.blocked() !== null || tooLong(text.length) !== null) return;
      if (waitsForFiles(intent)) return;
      if (resume !== null) return void deliver(intent, false, resume);
      const command = /^\/(side|btw|fork|clear)(?:\s+([\s\S]*))?$/i.exec(text);
      if (command && target.chat) {
        const [, name, rest = ""] = command;
        switch (name!.toLowerCase()) {
          case "side":
          case "btw":
            setDraft(key, "");
            void sideChat(rest.trim()).then((started) => {
              if (!started) restoreDraft(key, text);
            });
            return;
          case "fork":
            if (rest) break;
            void fork(draft(key));
            return;
          case "clear":
            if (rest) break;
            batch(() => {
              state.fresh.set(true);
              setDraft(key, "");
            });
            return;
        }
      }
      const approvals = options.approvals();
      if (approvals.length > 0 && text) {
        void refuse(approvals, text).then((done) => {
          if (!done) void deliver(intent, false);
        });
        return;
      }
      void deliver(intent, false);
    });

  effect(() => {
    const intent = held();
    if (intent === null) return;
    if (failed()) release();
    else if (!uploading()) send(intent);
  });

  /** A message is on its way, or the user is asked about it. */
  const busy = () => asking() || state.sending();

  return { send, held, busy, ready, release, hasContent, fork, sideChat, compacts };
}
