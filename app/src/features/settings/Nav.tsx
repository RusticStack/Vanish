// The settings' list of pages in the sidebar, with a search over every setting.
import { computed, effect, keymap, Scroll, signal, Text, untracked, View, cleanup, type InputRef, type ViewRef } from "nsh";
import { focusWithin, navigate, registerRegion, route, settingsDetails, settingsLabel, settingsNav, type SettingsPage } from "../../shell/api";
import { Button, editableFocus, Icon, Kbd, ListRow, SearchInput, SectionHeader } from "../../ui";
import type { Place } from "./catalogue/pages";
import { keybindingSearch } from "./keybindings/search";
import { reveal } from "./reveal";
import { searchSettings } from "./search";

const icons = new Map(settingsNav.flatMap((group) => group.items).map((item) => [item.page, item.icon]));
const owner = (page: SettingsPage) => settingsDetails[page]?.parent ?? page;

function Pages() {
  const current = () => {
    const at = route();
    return at.name === "settings" ? owner(at.page) : null;
  };
  return (
    <Each of={settingsNav} key={(group) => group.heading}>
      {(group) => (
        <View class="gap-0.5" role="group" accessibilityLabel={group().heading}>
          <SectionHeader label={group().heading} />
          <Each of={group().items} key={(item) => item.page}>
            {(item) => (
              <ListRow
                surface="sidebar"
                size="compact"
                icon={item().icon}
                title={item().label}
                class={current() === item().page ? undefined : "text-sidebar-muted-foreground"}
                selected={current() === item().page}
                onPress={() => navigate({ name: "settings", page: item().page })}
              />
            )}
          </Each>
        </View>
      )}
    </Each>
  );
}

function Result(props: { place: Place; active: boolean; onPress: () => void }) {
  let node: ViewRef | null = null;
  effect(() => {
    if (props.active) node?.reveal({ vertical: "nearest", animated: false });
  });
  return (
    <View
      ref={(ref) => {
        node = ref;
      }}
    >
      <ListRow
        surface="sidebar"
        leading={<Icon name={icons.get(owner(props.place.page))!} tone="sidebar-muted" />}
        title={props.place.title}
        subtitle={settingsLabel(props.place.page)}
        accessibilityLabel={`${props.place.title}, ${settingsLabel(props.place.page)}`}
        selected={props.active}
        onPress={props.onPress}
      />
    </View>
  );
}

export function SettingsNav() {
  const query = signal("");
  const active = signal(0);
  let field: InputRef | null = null;
  const searching = computed(() => query().trim() !== "");
  const inside = focusWithin();
  registerRegion("sidebar", () => field?.focus(), inside.focused);
  const results = () => searchSettings(query());
  const at = () => Math.min(active(), results().length - 1);

  const change = (text: string) => {
    query.set(text);
    active.set(0);
  };
  const open = (place: Place) => {
    if (place.search) keybindingSearch.set(place.search);
    if (place.id) reveal(place.page, place.id);
    else navigate({ name: "settings", page: place.page });
  };
  const move = (step: 1 | -1) => {
    const count = untracked(results).length;
    if (count > 0) active.set((untracked(at) + step + count) % count);
  };

  effect(() => {
    // While a field has the focus, "/" is a letter.
    if (!editableFocus()) cleanup(keymap.bind("/", () => field?.focus(), { scope: "app" }));
    cleanup(keymap.bind("mod+f", () => field?.focus(), { scope: "app" }));
  });

  return (
    <View class="min-h-0 flex-1 gap-1" {...inside.handlers}>
      <View class="px-2 pb-1">
        <SearchInput
          size="sm"
          ref={(ref) => {
            field = ref;
          }}
          accessibilityLabel="Search settings"
          placeholder="Search"
          value={query()}
          onChange={change}
          onKeyDown={(key) => {
            if (key === "ArrowDown") move(1);
            else if (key === "ArrowUp") move(-1);
            else if (key === "Escape") change("");
          }}
          onSubmit={() => {
            const place = untracked(results)[untracked(at)];
            if (place) open(place);
          }}
          trailing={
            searching() ? (
              <Button
                variant="ghost-muted"
                size="icon-micro"
                icon="x"
                accessibilityLabel="Clear settings search"
                onPress={() => {
                  change("");
                  field?.focus();
                }}
              />
            ) : (
              <Kbd label="/" />
            )
          }
        />
      </View>
      <Scroll class="min-h-0 flex-1" contentClass="gap-0.5 px-2 pb-3">
        <If when={searching()} else={<Pages />}>
          <If when={results().length === 0}>
            <Text class="px-2.5 py-2 text-sm text-sidebar-muted-foreground" accessibilityLiveRegion="polite">
              No settings found
            </Text>
          </If>
          <Each of={results()} key={(place) => `${place.page}/${place.title}`}>
            {(place, index) => <Result place={place()} active={index() === at()} onPress={() => open(place())} />}
          </Each>
        </If>
      </Scroll>
    </View>
  );
}
