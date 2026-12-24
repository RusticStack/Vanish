// The models of an account: which the picker offers, in what order, and ones the owner adds.
import { computed, signal, Text, untracked, View } from "nsh";
import { Button, cx, Field, Input, SearchInput, Select, Switch } from "../../../ui";
import type { Provider } from "../../../shell/api";
import type { Account, AccountModel, ModelChange } from "./data";
import { attempt, Section } from "./parts";
import { accountsData } from "./source";

const FILTER_FROM = 9;
const MAX_NAME = 256;
const examples: Record<Provider, string> = { claude: "claude-sonnet-5", codex: "gpt-6.7-codex-ultra-preview", antigravity: "gemini-3.1-pro" };

type Group = "favorite" | "shown" | "hidden";
type Line = { key: string; heading: string } | { key: string; model: AccountModel; group: Group; first: boolean; last: boolean };

const plural = (count: number, one: string, many: string) => `${count} ${count === 1 ? one : many}`;

/** Favorites, then the shown ones, then the hidden ones, each under its heading. */
function layOut(models: readonly AccountModel[], held: ReadonlyMap<string, boolean>, query: string): Line[] {
  const groupOf = (model: AccountModel): Group => (model.favorite ? "favorite" : (held.get(model.slug) ?? model.hidden) ? "hidden" : "shown");
  const wanted = query.trim().toLowerCase();
  const matches = (model: AccountModel) => !wanted || model.name.toLowerCase().includes(wanted) || model.slug.toLowerCase().includes(wanted);
  const lines: Line[] = [];
  const favorites = models.some((model) => model.favorite);
  for (const [group, heading] of [["favorite", "Favorites"], ["shown", favorites ? "All" : null], ["hidden", "Hidden from the picker"]] as const) {
    const members = models.filter((model) => groupOf(model) === group);
    const visible = members.filter(matches);
    if (visible.length === 0) continue;
    if (heading) lines.push({ key: `heading:${group}`, heading });
    for (const model of visible) lines.push({ key: model.slug, model, group, first: model === members[0], last: model === members[members.length - 1] });
  }
  return lines;
}

function CustomEditor(props: { model: AccountModel; others: readonly AccountModel[]; onSave: (name: string, optionsFrom: string | null) => void; onClose: () => void }) {
  const name = signal(props.model.name);
  const from = signal(props.model.optionsFrom ?? "");
  const save = () => props.onSave(name().trim() || props.model.slug, from() || null);
  return (
    <View class="mx-2 mb-2 gap-3 rounded-lg border border-border bg-muted p-3">
      <Field label="Name in the picker">
        <Input size="sm" accessibilityLabel="Name in the picker" value={name()} placeholder={props.model.slug} onChange={name.set} onSubmit={save} autoFocus />
      </Field>
      <Field label="Choices in the composer" help="Reasoning and fast mode are offered as for this model.">
        <Select accessibilityLabel="Choices in the composer" options={[{ value: "", label: "The provider's own" }, ...props.others.map((model) => ({ value: model.slug, label: model.name }))]} value={from()} onChange={from.set} />
      </Field>
      <View class="flex-row justify-end gap-2">
        <Button size="sm" variant="outline" label="Cancel" onPress={props.onClose} />
        <Button size="sm" label="Save" onPress={save} />
      </View>
    </View>
  );
}

export function Models(props: { server: string; account: Account }) {
  const data = accountsData();
  const query = signal("");
  // A model switched on or off keeps its place until the list is opened again, so rows do not jump away under the pointer.
  const held = signal<ReadonlyMap<string, boolean>>(new Map());
  const editing = signal<string | null>(null);
  const adding = signal(false);
  const slug = signal("");
  const problem = signal<string | null>(null);
  const models = () => props.account.models;
  const own = () => models().filter((model) => !model.isCustom);
  const allHidden = () => own().length > 0 && own().every((model) => model.hidden);
  const filterable = computed(() => models().length >= FILTER_FROM);
  const hasOwn = computed(() => own().length > 0);
  const addable = computed(() => props.account.provider !== "antigravity" && !adding());
  const lines = computed(() => layOut(models(), held(), filterable() ? query() : ""));
  const empty = computed(() => (lines().length > 0 ? null : models().length > 0 ? "No model matches." : props.account.auth.status === "authenticated" ? "The program has not reported its models yet." : "The models show after signing in."));
  const change = (what: ModelChange) => attempt("Could not change the models", () => data.changeModels(props.server, props.account.id, what));
  const count = () => {
    const favorites = models().filter((model) => model.favorite).length;
    const hidden = models().filter((model) => model.hidden).length;
    return [plural(models().length, "model", "models"), favorites ? plural(favorites, "favorite", "favorites") : null, hidden ? `${hidden} hidden` : null].filter(Boolean).join(" · ");
  };
  const hide = (model: AccountModel, hidden: boolean) => {
    held.update((map) => (map.has(model.slug) ? map : new Map(map).set(model.slug, model.hidden)));
    void change({ type: "hide", slugs: [model.slug], hidden });
  };
  const closeAdd = () => {
    adding.set(false);
    slug.set("");
    problem.set(null);
  };
  const add = async () => {
    const wanted = untracked(slug).trim();
    const known = untracked(models).find((model) => model.slug === wanted);
    problem.set(
      !wanted ? "Enter the model's id."
      : known ? (known.isCustom ? "This model is in the list already." : "This model comes with the provider already.")
      : wanted.length > MAX_NAME ? `An id has at most ${MAX_NAME} characters.`
      : null,
    );
    if (untracked(problem)) return;
    if (await change({ type: "add", slug: wanted })) closeAdd();
  };
  return (
    <Section
      title="Models"
      description={models().length > 0 ? count() : undefined}
      actions={
        <View class="flex-row flex-wrap items-center gap-2">
          {filterable() ? <SearchInput class="w-48" size="sm" accessibilityLabel="Filter models" placeholder="Filter models" value={query()} onChange={query.set} onKeyDown={(key) => key === "escape" && query.set("")} /> : null}
          {hasOwn() ? (
            <Button
              size="sm"
              variant="ghost-muted"
              label={allHidden() ? "Show all" : "Hide all"}
              onPress={() => {
                held.set(new Map());
                void change({ type: "hide", slugs: own().map((model) => model.slug), hidden: !allHidden() });
              }}
            />
          ) : null}
          {addable() ? <Button size="sm" variant="ghost-muted" icon="plus" label="Add model" onPress={() => adding.set(true)} /> : null}
        </View>
      }
    >
      <View class="px-2 pb-1">
        {adding() ? (
          <View class="gap-1 px-2 py-2">
            <View class="flex-row gap-2">
              <Input class="min-w-0 flex-1" size="sm" accessibilityLabel="Model id" placeholder={examples[props.account.provider]} value={slug()} invalid={problem() !== null} onChange={slug.set} onSubmit={() => void add()} onKeyDown={(key) => key === "escape" && closeAdd()} autoFocus />
              <Button size="sm" label="Add" onPress={() => void add()} />
              <Button size="sm" variant="outline" label="Cancel" onPress={closeAdd} />
            </View>
            {problem() ? <Text class="text-xs text-destructive-foreground" accessibilityLiveRegion="polite">{problem()}</Text> : null}
          </View>
        ) : null}
        {empty() ? <Text class="px-2 py-2 text-sm text-muted-foreground">{empty()}</Text> : null}
        <Each of={lines()} key={(line) => line.key}>
          {(line) => (
            <If when={"model" in line() ? (line() as Extract<Line, { model: AccountModel }>) : null} else={<Text class="px-2 pt-3 pb-1 text-xs font-medium text-muted-foreground" role="header">{(line() as { heading: string }).heading}</Text>}>
              {(row) => (
                <View>
                  <View class={cx("min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", row().model.hidden && "opacity-64")}>
                    <Button
                      size="icon-micro"
                      variant="ghost-muted"
                      icon={row().model.favorite ? "star-filled" : "star"}
                      selected={row().model.favorite}
                      accessibilityLabel={`Favorite ${row().model.name}`}
                      hint={row().model.favorite ? "Remove from favorites" : "Add to favorites"}
                      onPress={() => void change({ type: "favorite", slug: row().model.slug, favorite: !row().model.favorite })}
                    />
                    <Text class="min-w-0 shrink text-sm text-foreground truncate">{row().model.name}</Text>
                    <Text class="min-w-0 flex-1 font-mono text-2xs text-muted-foreground truncate">{row().model.name === row().model.slug ? "" : row().model.slug}</Text>
                    {[...(row().model.isCustom ? ["Added by you"] : []), ...row().model.notes].length > 0 ? (
                      <Text class="text-xs text-muted-foreground">{[...(row().model.isCustom ? ["Added by you"] : []), ...row().model.notes].join(" · ")}</Text>
                    ) : null}
                    <If when={!row().model.hidden && !query()}>
                      <View class="flex-row">
                        <Button size="icon-micro" variant="ghost-muted" icon="arrow-up" disabled={row().first} accessibilityLabel={`Move ${row().model.name} up`} hint="Move up" onPress={() => void change({ type: "move", slug: row().model.slug, by: -1 })} />
                        <Button size="icon-micro" variant="ghost-muted" icon="arrow-down" disabled={row().last} accessibilityLabel={`Move ${row().model.name} down`} hint="Move down" onPress={() => void change({ type: "move", slug: row().model.slug, by: 1 })} />
                      </View>
                    </If>
                    <If
                      when={row().model.isCustom}
                      else={<Switch size="sm" checked={!row().model.hidden} accessibilityLabel={`Show ${row().model.name} in the model picker`} onChange={(shown) => hide(row().model, !shown)} />}
                    >
                      <View class="flex-row">
                        <Button size="icon-micro" variant="ghost-muted" icon="pencil" accessibilityLabel={`Edit ${row().model.name}`} hint="Edit" onPress={() => editing.set(editing() === row().model.slug ? null : row().model.slug)} />
                        <Button size="icon-micro" variant="ghost-destructive" icon="x" accessibilityLabel={`Remove ${row().model.name}`} hint="Remove" onPress={() => void change({ type: "remove", slug: row().model.slug })} />
                      </View>
                    </If>
                  </View>
                  <If when={editing() === row().model.slug}>
                    <CustomEditor
                      model={row().model}
                      others={own()}
                      onClose={() => editing.set(null)}
                      onSave={(name, optionsFrom) => {
                        editing.set(null);
                        void change({ type: "edit", slug: row().model.slug, name, optionsFrom });
                      }}
                    />
                  </If>
                </View>
              )}
            </If>
          )}
        </Each>
      </View>
    </Section>
  );
}
