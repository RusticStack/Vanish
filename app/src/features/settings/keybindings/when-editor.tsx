// The condition of a shortcut: as text, and piece by piece.
import { signal, Text, untracked, View } from "nsh";
import { Button, Input, Select } from "../../../ui";
import { facts, joined, parts, parseWhen, unknownFacts, whenText, type When } from "./when";

const first: When = { type: "identifier", name: "terminalFocus" };

const options = (name: string) => {
  const list = facts.map((fact) => ({ value: fact.name, label: fact.name, description: fact.text }));
  return list.some((option) => option.value === name) ? list : [{ value: name, label: name, description: "Not known to this version" }, ...list];
};

const Remove = (props: { label: string; onPress: () => void }) => (
  <Button variant="ghost-muted" size="icon-xs" icon="x" accessibilityLabel={props.label} hint={props.label} onPress={props.onPress} />
);

/** One question: a fact, and whether it has to hold or not. */
function Fact(props: { name: string; negated: boolean; onChange: (node: When) => void; onRemove?: () => void }) {
  const node = (name: string, negated: boolean): When => (negated ? { type: "not", node: { type: "identifier", name } } : { type: "identifier", name });
  return (
    <View class="flex-row items-center gap-1.5">
      <Select
        class="w-18 min-w-18"
        size="compact"
        accessibilityLabel={`Whether ${props.name} has to hold`}
        options={[
          { value: "is", label: "is" },
          { value: "not", label: "is not" },
        ]}
        value={props.negated ? "not" : "is"}
        onChange={(value) => props.onChange(node(props.name, value === "not"))}
      />
      <Select
        class="min-w-0 flex-1"
        size="compact"
        accessibilityLabel="Condition"
        options={options(props.name)}
        value={props.name}
        onChange={(name) => props.onChange(node(name, props.negated))}
      />
      <If when={props.onRemove}><Remove label="Remove this condition" onPress={() => props.onRemove?.()} /></If>
    </View>
  );
}

function Node(props: { node: When; depth: number; onChange: (node: When) => void; onRemove?: () => void }) {
  const node = () => props.node;
  const negated = () => {
    const at = node();
    return at.type === "not" ? at.node : null;
  };
  const fact = () => {
    const at = negated() ?? node();
    return at.type === "identifier" ? at.name : null;
  };
  return (
    <If
      when={fact()}
      else={
        <If when={negated()} else={<Group node={node()} depth={props.depth} onChange={props.onChange} onRemove={props.onRemove} />}>
          <View class="gap-1.5">
            <View class="flex-row items-center gap-1.5">
              <Text class="min-w-0 flex-1 text-xs text-muted-foreground">Not all of this:</Text>
              <Button variant="ghost-muted" size="xs" label="Turn around" onPress={() => props.onChange(negated()!)} />
              <If when={props.onRemove}><Remove label="Remove this group" onPress={() => props.onRemove?.()} /></If>
            </View>
            <View class="border-l border-border pl-3">
              <Node node={negated()!} depth={props.depth + 1} onChange={(inner) => props.onChange({ type: "not", node: inner })} />
            </View>
          </View>
        </If>
      }
    >
      {(name) => <Fact name={name()} negated={negated() !== null} onChange={props.onChange} onRemove={props.onRemove} />}
    </If>
  );
}

function Group(props: { node: When; depth: number; onChange: (node: When) => void; onRemove?: () => void }) {
  const type = () => (props.node.type === "or" ? "or" : "and");
  const children = () => parts(props.node, type());
  const change = (nodes: readonly When[], as: "and" | "or" = type()) => props.onChange(joined(nodes, as) ?? first);
  return (
    <View class="gap-1.5">
      <View class="flex-row flex-wrap items-center gap-1.5">
        <Select
          class="w-32 min-w-32"
          size="compact"
          accessibilityLabel="How the conditions combine"
          options={[
            { value: "and", label: "All of these" },
            { value: "or", label: "Any of these" },
          ]}
          value={type()}
          onChange={(value) => change(children(), value as "and" | "or")}
        />
        <Button variant="outline" size="xs" icon="plus" label="Condition" onPress={() => change([...children(), first])} />
        <Button
          variant="outline"
          size="xs"
          icon="plus"
          label="Group"
          onPress={() => change([...children(), { type: type() === "and" ? "or" : "and", left: first, right: { type: "not", node: first } }])}
        />
        <If when={props.onRemove}><Remove label="Remove this group" onPress={() => props.onRemove?.()} /></If>
      </View>
      <View class="gap-1.5 border-l border-border pl-3">
        <Each of={children()} key={(_, index) => index}>
          {(child, index) => (
            <Node
              node={child()}
              depth={props.depth + 1}
              onChange={(next) => change(children().map((other, at) => (at === index() ? next : other)))}
              onRemove={() => change(children().filter((_, at) => at !== index()))}
            />
          )}
        </Each>
      </View>
    </View>
  );
}

/** Calls `onChange` with every text that can be read, and `onValid` with whether the typed one can. */
export function WhenEditor(props: { value: string; onChange: (when: string) => void; onValid: (valid: boolean) => void }) {
  const typed = signal(untracked(() => props.value));
  const tree = () => parseWhen(typed());
  const wrong = () => tree() === undefined;
  const unknown = () => unknownFacts(tree() ?? null);
  const type = (text: string) => {
    typed.set(text);
    const valid = parseWhen(text) !== undefined;
    props.onValid(valid);
    if (valid) props.onChange(text.trim());
  };
  const put = (node: When | null) => type(whenText(node));
  return (
    <View class="gap-3 py-1">
      <View class="gap-1">
        <Text class="text-sm font-medium text-foreground">When the shortcut works</Text>
        <Input accessibilityLabel="Condition as text" size="sm" placeholder="Always" invalid={wrong()} value={typed()} onChange={type} />
        {wrong() ? (
          <Text class="text-xs text-destructive-foreground" accessibilityLiveRegion="polite">
            Use the names below with !, &&, || and parentheses.
          </Text>
        ) : unknown().length > 0 ? (
          <Text class="text-xs text-warning-foreground" accessibilityLiveRegion="polite">
            {`Vanish does not know ${unknown().join(", ")}, so this may never hold. It can still be saved.`}
          </Text>
        ) : null}
      </View>
      <If
        when={tree()}
        else={
          <If when={!wrong()}>
            <View class="flex-row gap-2">
              <Button variant="outline" size="xs" icon="plus" label="Condition" onPress={() => put(first)} />
              <Button variant="outline" size="xs" icon="plus" label="Group" onPress={() => put({ type: "or", left: first, right: { type: "not", node: first } })} />
            </View>
          </If>
        }
      >
        {(node) => (
          <View class="gap-2">
            <Node node={node()} depth={0} onChange={put} onRemove={() => put(null)} />
            <If when={node().type === "identifier" || node().type === "not"}>
              <Button variant="outline" size="xs" class="self-start" icon="plus" label="Condition" onPress={() => put({ type: "and", left: node(), right: first })} />
            </If>
          </View>
        )}
      </If>
    </View>
  );
}
