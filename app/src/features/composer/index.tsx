// Where the user writes to the agents, and where the agents' requests are answered.
import { computed, cleanup, effect, Keyboard, keyboardFrame, signal, Text, untracked, View, type PasteEvent, type ViewRef } from "nsh";
import { currentWindow } from "nsh/desktop";
import { Live } from "vanish-native";
import { Button, cx, editableFocus, Icon, onPhone, phone, toast } from "../../ui";
import {
  attempt,
  chatWidths,
  contextId,
  currentChat,
  draft,
  draftCarries,
  draftContexts,
  draftKey,
  navigate,
  provideKeyContext,
  putContext,
  registerCommands,
  registerRegion,
  removeContext,
  runCommand,
  setDraft,
  setting,
  shortcutFor,
  takeOfferedFiles,
  type ChatProps,
} from "../../shell/api";
import { scrollChat } from "../../shell/chat-scroll";
import { chatLink, draggedChats, draggedFile } from "../../shell/composer";
import { clearContexts, moveContexts } from "../../shell/contexts";
import { pathOf } from "../../shell/file-uri";
import { setNextModel } from "../../shell/next-model";
import { openAccounts } from "../../shell/project-settings";
import { provideDraftFiles } from "../../shell/unsent";
import { BranchNotice } from "../../shell/git";
import { AddSecretDialog, type PastedKey } from "./add-secret";
import { AttachmentStrip } from "./attachments";
import { composing, provideComposing, type NewFile, type Notice, type QueuedMessage, type Stashed, type Suggestion, type Target } from "./data";
import { Field, type FieldHandle, type OpenTrigger } from "./field";
import { fixtureComposing } from "./fixture";
import { AttachButton, PermissionMenu, PlanSwitch, RoundButton, StopButton, UsageMeter } from "./footer";
import { forgetLater, isSentLater } from "./later";
import { deliveryFor, LARGE_PASTE, tokenText, tooLong } from "./logic";
import { ModelPicker } from "./model-picker";
import { nativeComposing } from "./native";
import { editKey, outbox, sideChatStarted, type Intent } from "./outbox";
import { usePromptLinks } from "./prompt-link";
import { questionFlow } from "./question";
import { GoalLine, Notices, Queue } from "./queue";
import { Requests } from "./requests";
import { StashButton } from "./stash";
import { appendDraft, composerState, frontRequest, hasKeys, takeKeys, typingGate } from "./state";
import { Strip } from "./strip";
import { SuggestionList, suggestions } from "./suggestions";

provideComposing(Live.fixtures() ? fixtureComposing : nativeComposing);
if (Live.fixtures()) provideDraftFiles({ move: (from, to) => void fixtureComposing(from).moveTo(to), drop: (at) => fixtureComposing(at).set.attachments.set([]) });

/** A lost connection is mentioned after this long: most come back sooner. */
const OFFLINE_AFTER = 2_000;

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
  const gate = typingGate();
  gate.reset(untracked(data.requests));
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
  const textKey = computed(() => question()?.draftKey() ?? (state.editing() ? editKey(state.editing()!) : key));
  const text = () => draft(textKey());
  const literal = () => question() !== null || state.editing() !== null;
  effect(() => {
    // The message being edited went out: its text stays with the chat's draft.
    const editing = state.editing();
    if (editing === null || data.queue().some((message) => message.runId === editing)) return;
    untracked(() => {
      if (state.sending()) return;
      const left = draft(editKey(editing)).trim();
      state.editing.set(null);
      setDraft(editKey(editing), "");
      if (left && !draft(key)) appendDraft(key, left);
      toast({ type: "info", title: "The message is no longer waiting", description: left ? "Your edit is in the message field." : undefined });
    });
  });

  const out = outbox({ target, data, state, question, approvals });
  const later = computed(() => isSentLater(key));
  const holds = () => out.held() !== null || later();
  const release = () => {
    out.held.set(null);
    untracked(() => !state.sending() && forgetLater(key));
  };
  const menu = suggestions(() => data);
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

  // An open chat is ready to be written to, or its request to be answered.
  queueMicrotask(() => {
    if (justStarted) return focusField();
    if (beside || untracked(editableFocus)) return;
    if (card && untracked(front)) card.focus();
    else if (target.chat === null) focusField();
    else backToField();
  });

  const attach = async (files: readonly NewFile[]) => {
    if (question()) {
      toast({ type: "info", title: "This question takes text only" });
      return false;
    }
    return attempt("Could not attach the file", data.attach(files).then((links) => links && field?.insert(`${links} `)));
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
    const files: NewFile[] = [...paste.uris.map((uri) => ({ path: pathOf(uri) })), ...paste.files.map((file) => ({ file }))];
    // A program that copies a picture and its text means the text.
    if (files.length > 0 && !(paste.text && paste.uris.length === 0)) {
      void attach(files);
      return true;
    }
    if (!question() && data.hasKey(paste.text)) {
      const key = data.onlyKey(paste.text);
      if (key) addingSecret.set({ ...key, text: paste.text });
      else void secure(paste.text);
      return true;
    }
    const chat = literal() ? null : data.pastedChat(paste.text);
    if (chat) {
      field?.insertWord(chat);
      return true;
    }
    if (paste.text.length < LARGE_PASTE || question()) return false;
    void attach([{ name: "pasted-text.txt", text: paste.text }]);
    return true;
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
    field?.accept(suggestion, trigger);
    switch (suggestion.action) {
      case "model":
        runCommand("modelPicker.toggle");
        return;
      case "clear":
        state.fresh.set(true);
        break;
      case "fork":
        void out.fork();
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

  const edit = (message: QueuedMessage) => {
    setDraft(editKey(message.runId), message.text);
    state.editing.set(message.runId);
    queueMicrotask(focusField);
  };
  const cancelEdit = () => {
    const editing = untracked(state.editing);
    state.editing.set(null);
    if (editing) setDraft(editKey(editing), "");
    queueMicrotask(focusField);
  };

  const canStash = computed(() => !literal() && (/\S/.test(draft(key)) || data.attachments().length > 0));
  const stash = async () => {
    const text = untracked(() => draft(key));
    const leaving = `stash/${key}`;
    setDraft(key, "");
    moveContexts(key, leaving);
    try {
      moveContexts(leaving, stashKey((await data.stash(text)) ?? ""));
    } catch (error) {
      toast({ type: "error", title: "Could not put the prompt aside", description: error instanceof Error ? error.message : String(error) });
      moveContexts(leaving, key);
      appendDraft(key, text);
    }
    focusField();
  };
  const unstash = async (entry: Stashed) => {
    const back = async () => {
      const text = await data.unstash(entry.id);
      moveContexts(stashKey(entry.id), key);
      if (text) appendDraft(key, text);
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
    const add = (id: string, tone: Notice["tone"], title: string, detail: string | null, action?: string) =>
      own.push({ id, tone, title, detail, actions: action ? [{ id, label: action }] : [], dismissible: false });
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
    if (question()) return own;
    if (state.editing()) add("editing", "info", "Editing a waiting message", null, "Cancel");
    if (state.fresh()) add("fresh", "info", "Your next message starts a fresh session", "The agent will not see earlier messages.", "Keep the session");
    if (later()) add("held", "info", "Sent once your computer is back", "It goes out while Vanish is open.", "Cancel");
    else if (out.held()) add("held", "info", "Sending once the files are uploaded", null, "Cancel");
    return [...data.notices(), ...own];
  };
  const act = (notice: Notice, action: string | null) => {
    if (notice.id === "editing") cancelEdit();
    else if (notice.id === "fresh") state.fresh.set(false);
    else if (notice.id === "held") release();
    else if (action === "reconnect") data.reconnect();
    else if (action === "disconnect") void attempt("Could not disconnect", data.disconnect()).then((done) => done && navigate({ name: "home" }));
    else if (action === "set-up") openAccounts(target.server);
    else void attempt("That did not work", data.act(notice.id, action));
  };

  // The button at the end.
  const running = () => data.turn().phase !== "idle";
  const stopping = () => data.turn().phase === "stopping" && !data.turn().stopTimedOut;
  const hasContent = computed(() => (literal() ? /\S/.test(text()) : out.hasContent()));
  const refuses = computed(() => approvals().length > 0 && /\S/.test(draft(key)));
  const offersCompaction = () => data.compaction() !== null && !literal() && !state.fresh() && !running();
  const asking = () => front() !== undefined;
  const hint = () => {
    const asked = front();
    if (asked?.plan) return "Say what to change in the plan";
    if (approvals().length === 0) return "Ask anything. @ files, $ skills, / commands";
    return approvals()[0]!.approval!.supportsFeedback ? "Decline and say what to do instead" : "Decline and send a message instead";
  };
  const button = computed((): { icon: Parameters<typeof RoundButton>[0]["icon"]; label: string; hint: string; disabled: boolean } | null => {
    const flow = question();
    if (flow) return { icon: flow.last() ? "check" : "arrow-right", label: flow.last() ? (flow.count() > 1 ? "Submit answers" : "Submit answer") : "Next question", hint: flow.last() ? "Send the answer" : "Next question", disabled: !flow.complete() || state.answered().has(front()!.id) || !data.connected() };
    if (state.editing()) return { icon: "check", label: "Save the waiting message", hint: "Save", disabled: !hasContent() };
    if (!hasContent()) {
      if (running()) return null;
      if (data.turn().canResume) return { icon: "play", label: "Resume", hint: "Go on where the agent stopped", disabled: !data.connected() };
    }
    const why = data.blocked() ?? length();
    const disabled = !hasContent() || why !== null;
    if (refuses()) {
      const reason = approvals()[0]!.approval!.supportsFeedback;
      return { icon: "arrow-up", label: reason ? "Decline with this reason" : "Decline and send", hint: reason ? "Declines the request and tells the agent why" : "Declines the request and sends your message", disabled };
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
    { id: "composer.stash", title: "Put the prompt aside", icon: "bookmark", enabled: () => canStash() || (!literal() && data.stashed().length > 0), run: () => void (canStash() ? stash() : unstash(data.stashed()[0]!)) },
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
  const droppedFile = (value: unknown) => (untracked(literal) ? null : draggedFile(value));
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
        else if (path) putContext(key, { id: contextId(), kind: "mention", label: path.split("/").at(-1) || path, path });
        focusField();
      }}
      onFocusIn={useKeys}
      testID="composer"
    >
      <View class={cx("w-full", chatWidths[setting("chatWidth")])}>
        <Notices notices={notices()} onAct={act} />
        <If when={!question()}>
          <GoalLine data={data} />
          <Queue data={data} server={target.server} editing={state.editing()} onEdit={edit} />
        </If>
        <Requests data={data} state={state} requests={waiting()} fieldFocused={fieldFocused()} onCard={(made) => (card = made)} />
        <If when={target.chat}>{(chat) => <BranchNotice chat={chat()} typed={hasContent()} />}</If>
        <View
          ref={(made: ViewRef) => box.set(made)}
          onLayout={(event) => width.set(event.bounds.size.width)}
          class={cx("rounded-2xl border bg-card", carriedOver() ? "border-primary" : fieldFocused() ? "border-ring/50" : "border-border")}
        >
          <If when={!literal()}>
            <AttachmentStrip
              attachments={data.attachments()}
              contexts={draftContexts(key)}
              onRemove={data.detach}
              onRetry={data.retryAttachment}
              onRemoveContext={(id) => removeContext(key, id)}
            />
          </If>
          <Each of={[textKey()]} key={(value) => value}>
            {(value) => (
              <Field
                textKey={value()}
                ref={(made) => {
                  // The text of another key takes over with the focus.
                  const focused = untracked(fieldFocused);
                  field = made;
                  if (made && focused) queueMicrotask(made.focus);
                }}
                placeholder={question()?.placeholder() ?? hint()}
                accessibilityLabel={question() ? "Your answer" : "Message"}
                readOnly={question() !== null && !question()!.question().allowCustomAnswer}
                requiresModifier={newLineOnEnter()}
                rich={setting("composerRichTextEnabled")}
                offered={literal() || asking() ? null : data.nextPrompt()}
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
                recall={(steps) => (untracked(literal) ? Promise.resolve(null) : data.history(steps))}
                onFocus={() => fieldFocused.set(true)}
                onBlur={() => {
                  fieldFocused.set(false);
                  gate.release();
                }}
              />
            )}
          </Each>
          <If when={length()}>
            <View class="flex-row items-center gap-1.5 px-4 pt-1" role="alert">
              <Icon name="circle-alert" size="sm" tone="destructive" />
              <Text class="min-w-0 flex-1 text-xs text-destructive-foreground">{length()}</Text>
            </View>
          </If>
          <View class={cx("min-h-11 flex-row items-center px-2 pb-2 pt-1", !onPhone() && "gap-1")}>
            <If when={!question()}>
              <AttachButton data={data} ref={(view) => (afterField = view)} disabled={state.editing() !== null} onFiles={attach} onSecret={() => addingSecret.set("new")} onClosed={backToField} />
              <PlanSwitch data={data} disabled={false} />
              <StashButton data={data} onTake={(entry) => void unstash(entry)} onDrop={(entry) => clearContexts(stashKey(entry.id))} onClosed={backToField} />
            </If>
            <If when={(question()?.index() ?? 0) > 0}>
              <Button variant="ghost-muted" size="sm" icon="arrow-left" label="Previous" accessibilityLabel="Previous question" onPress={() => question()?.back()} />
            </If>
            <View class="min-w-0 flex-1" />
            <If when={!question()}>
              <UsageMeter data={data} />
              <View class="min-w-0 shrink">
                <ModelPicker data={data} disabled={state.editing() !== null} onClosed={backToField} />
              </View>
              {target.chat ? <PermissionMenu data={data} size="sm" disabled={false} onClosed={backToField} /> : null}
            </If>
            <If when={offersCompaction()}>
              <Button
                variant="ghost-muted"
                size="sm"
                icon="minimize-2"
                label={`${state.keepHistory() ? "Keep" : "Compact"} ${tokenText(data.compaction() ?? 0)}`}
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
          <Strip target={target} data={data} onClosed={backToField} />
        </If>
      </View>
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
