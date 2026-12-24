// Sending: every way a message leaves the field, and what happens when it does not arrive.
import { batch, cleanup, computed, effect, signal, untracked } from "nsh";
import { onPhone, toast } from "../../ui";
import { attempt, clearContexts, currentChat, draft, draftContexts, draftKey, findProject, navigate, openSurface, putContext, runCommand, sameChat, setDraft, type DraftContext } from "../../shell/api";
import { draftGroup, setDraftGroup } from "../../shell/draft-group";
import { approveWorktreeCommands, clearWorkspaceChoice, keepRepositories, workspaceChoice } from "../../shell/git";
import { nextNewChat } from "../../shell/new-chat";
import type { AgentRequest, Composing, Outgoing, Target } from "./data";
import { forgetLater, idOfMessage, sendLater } from "./later";
import { deliveryFor, tooLong } from "./logic";
import type { QuestionFlow } from "./question";
import { answerOnce, appendDraft, type ComposerState } from "./state";

/**
 * How it is sent: `alternate` steers where Enter queues and the reverse, `background` starts
 * a new chat without opening it, `new` and `next` go on to another chat.
 */
export type Intent = "send" | "alternate" | "background" | "new" | "next";

export const editKey = (runId: string) => `edit/${runId}`;
/** The text on its way. It is back in the field after a crash before the server had it. */
const copyKey = (key: string) => `sending/${key}`;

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
}) {
  const { target, data, state } = options;
  const { key } = state;
  /** Waits for attachments. */
  const held = signal<Intent | null>(null);

  if (!untracked(state.sending)) {
    const left = untracked(() => draft(copyKey(key)));
    if (left) {
      if (!untracked(() => draft(key))) setDraft(key, left);
      setDraft(copyKey(key), "");
    }
  }

  let shown = true;
  cleanup(() => (shown = false));
  const compacts = () => data.compaction() !== null && !state.keepHistory() && !state.fresh();
  // Asked by every shortcut: it may change only when its answer does, not with every key.
  const hasContent = computed(() => /\S/.test(draft(key)) || data.attachments().length > 0 || draftContexts(key).some((context) => context.kind !== "response"));
  const uploading = () => data.attachments().some((file) => file.state === "preparing" || file.state === "uploading");

  const giveBack = ({ id, text, contexts }: Outgoing, error: unknown) => {
    for (const context of contexts) putContext(key, context);
    if (!untracked(() => draft(key))) {
      setDraft(key, text);
      // The computer went away under it: a phone sends it once it is back.
      if (onPhone() && !untracked(data.connected)) return sendLater(key, target, id);
      forgetLater(key);
      toast({ type: "error", title: "Message not sent", description: errorText(error) });
      return;
    }
    forgetLater(key);
    toast({
      type: "error",
      title: "Message not sent",
      description: `${errorText(error)} What you typed since then was kept.`,
      actions: [{ label: "Put it back", onPress: () => appendDraft(key, text) }],
    });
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

  /** The user is asked about the project's commands. */
  const asking = signal(false);
  const deliver = async (intent: Intent) => {
    const written = () => untracked(() => draft(key)).trim();
    const text = written();
    const { projectId } = target;
    if (!target.chat && projectId !== null && workspaceChoice(target.server, projectId).mode === "worktree") {
      // A project's own commands for new worktrees run only after the user agreed to them.
      if (untracked(asking)) return;
      asking.set(true);
      const agreed = await approveWorktreeCommands(target.server, projectId);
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
    const message: Outgoing = {
      id: idOfMessage(key),
      text,
      attachments: data.attachments().map((file) => file.id),
      selection: data.selection(),
      runtimeMode: data.runtimeMode(),
      interactionMode: data.interactionMode(),
      delivery: deliveryFor(data.turn(), data.followUp(), intent === "alternate"),
      freshContext: state.fresh(),
      compactFirst: compacts() && !/^\/compact(\s|$)/i.test(text),
      contexts,
      workspace: target.chat ? null : workspaceChoice(target.server, target.projectId),
      group: target.chat ? null : draftGroup(key),
    };
    batch(() => {
      state.sending.set(true);
      asking.set(false);
      setDraft(copyKey(key), text);
      setDraft(key, "");
      clearContexts(key);
      state.fresh.set(false);
    });
    try {
      const chat = await data.send(message);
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
      if (message.freshContext) state.fresh.set(true);
      giveBack(message, error);
    } finally {
      setDraft(copyKey(key), "");
      state.sending.set(false);
    }
  };

  /** A message while approvals wait answers them: as the reason of a refusal, or in place of it. */
  const refuse = async (approvals: readonly AgentRequest[], text: string): Promise<boolean> => {
    const first = approvals[0]!;
    if (first.approval!.supportsFeedback) {
      if (await answerOnce(state, first, () => data.decide(first, "decline", text))) setDraft(key, "");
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

  const fork = async () => {
    setDraft(key, "");
    await attempt("Could not fork the chat", data.fork().then((chat) => navigate({ name: "chat", chat })));
  };

  const saveEdit = async (runId: string, intent: Intent) => {
    const text = untracked(() => draft(editKey(runId))).trim();
    if (!text) return;
    state.sending.set(true);
    try {
      await data.editQueued(runId, text);
      batch(() => {
        state.editing.set(null);
        setDraft(editKey(runId), "");
      });
      if (intent === "alternate") await data.sendQueued(runId);
    } catch (error) {
      toast({ type: "error", title: "Could not save the waiting message", description: errorText(error) });
    } finally {
      state.sending.set(false);
    }
  };

  const send = (intent: Intent): void =>
    untracked(() => {
      held.set(null);
      const question = options.question();
      if (question) {
        question.forward();
        return;
      }
      const editing = state.editing();
      if (editing) {
        if (!state.sending()) void saveEdit(editing, intent);
        return;
      }
      const text = draft(key).trim();
      if (!data.connected()) {
        // A phone is away often, and is put back into the pocket after sending.
        if (onPhone() && hasContent() && tooLong(text.length) === null) return sendLater(key, target, idOfMessage(key));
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
      if (state.sending()) {
        toast({ type: "info", title: "Still sending your previous message", description: "Send again once it is through." });
        return;
      }
      if (data.attachments().some((file) => file.state === "failed")) {
        toast({ type: "error", title: "An upload failed", description: "Try it again or remove it, then send." });
        return;
      }
      if (uploading()) {
        held.set(intent);
        return;
      }
      const command = /^\/(side|btw|fork|clear)(?:\s+([\s\S]*))?$/i.exec(text);
      if (command && target.chat) {
        const [, name, rest = ""] = command;
        switch (name!.toLowerCase()) {
          case "side":
          case "btw":
            setDraft(key, "");
            void sideChat(rest.trim()).then((started) => {
              if (!started && !untracked(() => draft(key))) setDraft(key, text);
            });
            return;
          case "fork":
            if (rest) break;
            void fork();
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
          if (!done) void deliver(intent);
        });
        return;
      }
      void deliver(intent);
    });

  effect(() => {
    const intent = held();
    if (intent === null) return;
    if (data.attachments().some((file) => file.state === "failed")) held.set(null);
    else if (!uploading()) send(intent);
  });

  /** A message is on its way, or the user is asked about it. */
  const busy = () => asking() || state.sending();

  return { send, held, busy, hasContent, fork, sideChat, compacts };
}

export type Outbox = ReturnType<typeof outbox>;
