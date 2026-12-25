import { computed, cleanup, Text, untracked, View } from "nsh";
import { Button as Press, TextView } from "nsh/base";
import { Button, cx, focusRing, Icon, Kbd, phone, ScrollArea, toast } from "../../ui";
import { draft, setDraft } from "../../shell/api";
import type { AgentRequest, Composing } from "./data";
import { leastChoices, resolveAnswer, resolveAnswers } from "./logic";
import { prose } from "./plan";
import { RequestFrame, useNumberKeys, type RequestCardProps } from "./request-frame";
import {
  answerDraft,
  answerKey,
  answerOnce,
  appendDraft,
  chooseOption,
  clearSelection,
  dropTypedAnswers,
  keepTypedAnswers,
  questionIndex,
  showQuestion,
  type ComposerState,
} from "./state";

/** A chosen option is shown for this long before the next question takes its place. */
const ADVANCE = 200;

/** The question that waits in front, and how its answer goes on. The text field writes into it. */
export function questionFlow(data: Composing, state: ComposerState, request: () => AgentRequest) {
  const questions = () => request().question!.questions;
  const index = () => Math.min(questionIndex(state, request()), questions().length - 1);
  const question = () => questions()[index()]!;
  const last = () => index() === questions().length - 1;
  const drafts = (id: string) => answerDraft(data, state, request(), questions().find((item) => item.id === id)!);
  /** Where the files of each question are. */
  const places = () => questions().filter((item) => item.allowCustomAnswer).map((item) => ({ question: item.id, slot: answerKey(request(), item) }));
  const complete = () => (last() ? resolveAnswers(questions(), drafts) !== null : resolveAnswer(question(), drafts(question().id)) !== null);
  const go = (by: number) => showQuestion(state, untracked(request), untracked(index) + by);
  return {
    index,
    count: () => questions().length,
    question,
    last,
    complete,
    draftKey: () => answerKey(request(), question()),
    /** The files of its answer; null when it takes only an option. */
    files: () => (question().allowCustomAnswer ? data.filesOf(answerKey(request(), question())) : null),
    /** The files that go out next: all of them, with the last answer. */
    leaving: () => (last() ? places().flatMap((place) => data.filesOf(place.slot).attachments()) : []),
    back: () => go(-1),
    /** Goes to the next question, or sends the answers after the last. */
    forward() {
      if (!untracked(complete)) return;
      if (!untracked(last)) {
        go(1);
        return;
      }
      const asked = untracked(request);
      const answers = untracked(() => resolveAnswers(questions(), drafts))!;
      const files = untracked(places).filter((place) => untracked(data.filesOf(place.slot).attachments).length > 0);
      void answerOnce(state, asked, () => data.answer(asked, answers, files)).then((sent) => {
        if (sent) dropTypedAnswers(asked);
      });
    },
    /** The field changed: a typed answer takes the place of the chosen option. */
    typed(text: string) {
      if (text.trim()) clearSelection(state, untracked(request), untracked(question));
    },
    placeholder: () =>
      !question().allowCustomAnswer
        ? "Choose an option above"
        : question().options.length === 0
          ? "Type your answer"
          : "Type your own answer, or choose an option above",
  };
}

export type QuestionFlow = ReturnType<typeof questionFlow>;

export function QuestionCard(props: RequestCardProps) {
  const flow = questionFlow(props.data, props.state, () => props.request);
  const chosen = () => answerDraft(props.data, props.state, props.request, flow.question());
  const typed = () => chosen().text.trim() !== "";
  let advancing: number | null = null;
  const stop = () => {
    if (advancing !== null) clearTimeout(advancing);
    advancing = null;
  };
  cleanup(stop);

  const choose = (at: number) => {
    const question = flow.question();
    const option = question.options[at];
    if (!option || props.disabled) return;
    stop();
    const key = answerKey(props.request, question);
    const text = untracked(() => draft(key)).trim();
    if (text) {
      setDraft(key, "");
      appendDraft(props.state.key, text);
      toast({ type: "info", title: "Your typed text was set aside", description: "It is back in the message field once the question is answered." });
    }
    chooseOption(props.state, props.request, question, option.value);
    if (!question.multiSelect) advancing = setTimeout(flow.forward, ADVANCE);
  };
  useNumberKeys(props.data, () => (props.disabled ? 0 : flow.question().options.length), choose);

  const dismissible = computed(() => props.request.question?.dismissible ?? false);
  const dismiss = () =>
    void answerOnce(props.state, props.request, () => props.data.dismissQuestion(props.request)).then((sent) => {
      if (sent) keepTypedAnswers(props.data, props.state, props.request);
    });

  return (
    <RequestFrame
      icon="circle-question-mark"
      title={flow.question().header}
      onFold={props.onFold}
      note={flow.count() > 1 ? `${flow.index() + 1}/${flow.count()}` : null}
      problem={props.request.problem ?? props.state.failures().get(props.request.id)}
      actions={() =>
        dismissible() ? (
          <Button variant="ghost-muted" size="icon-xs" icon="x" accessibilityLabel="Dismiss question without answering" hint="Dismiss question without answering" disabled={props.disabled} onPress={dismiss} />
        ) : undefined
      }
    >
      <ScrollArea class="max-h-96" contentClass="gap-2">
        <Each of={[flow.question()]} key={(question) => question.id}>
          {(question) => (
            <View class="gap-2">
              <TextView markdown={question().question} classes={prose} selectable class="text-sm" />
              <If when={leastChoices(question())}>{(words) => <Text class="px-2 text-xs text-muted-foreground">{words()}</Text>}</If>
              <View
                class="gap-0.5"
                role={question().multiSelect ? "group" : "radiogroup"}
                accessibilityLabel={question().question}
              >
                <Each of={question().options} key={(option) => option.value}>
                  {(option, at) => {
                    const on = () => !typed() && chosen().selected.includes(option().value);
                    return (
                      <View>
                        <Press
                          class={cx("min-h-9 flex-row items-center gap-2.5 rounded-lg px-2 py-1.5 hover:bg-accent selected:bg-accent disabled:opacity-64", phone("min-h-12"), focusRing)}
                          disabled={props.disabled}
                          selected={on()}
                          role={question().multiSelect ? "checkbox" : "radio"}
                          accessibilityLabel={option().label}
                          accessibilityState={{ checked: on() }}
                          onPress={() => choose(at())}
                        >
                          <View
                            class={cx(
                              "size-4 shrink-0 items-center justify-center border",
                              question().multiSelect ? "rounded" : "rounded-full",
                              on() ? "border-primary bg-primary" : "border-input bg-input/32",
                            )}
                          >
                            <If when={on()}><If when={question().multiSelect} else={<View class="size-1.5 rounded-full bg-primary-foreground" />}><Icon name="check" size="xs" tone="primary-foreground" /></If></If>
                          </View>
                          <View class="min-w-0 flex-1">
                            <Text class="text-sm font-medium text-foreground">{option().label}</Text>
                            <If when={option().description && option().description !== option().label}><Text class="text-xs text-muted-foreground">{option().description}</Text></If>
                          </View>
                          <If when={at() < 9 ? props.keyFor(at()) : undefined}>{(keys) => <Kbd keys={keys()} />}</If>
                        </Press>
                        <If when={option().preview}>{(preview) => <TextView markdown={preview()} classes={prose} selectable class="px-2 pb-1 pl-8.5 text-xs" />}</If>
                      </View>
                    );
                  }}
                </Each>
              </View>
            </View>
          )}
        </Each>
      </ScrollArea>
    </RequestFrame>
  );
}
