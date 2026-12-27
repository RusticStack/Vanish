// The settings' list of pages in the sidebar, with a search over every setting.
import { computed, effect, keymap, List, Scroll, signal, Text, untracked, View, cleanup, type InputRef, type ListRef, type ViewRef } from "nsh";
import { focusWithin, navigate, registerRegion, route, settingsDetails, settingsLabel, settingsNav, type SettingsPage } from "../../shell/api";
import { Button, editableFocus, focusKeys, Icon, Kbd, ListRow, scrollToNearest, SearchInput, SectionHeader } from "../../ui";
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

function Result(props: { place: Place; index: number; active: boolean; rows: Map<number, ViewRef>; onPress: () => void }) {
  let view: ViewRef | null = null;
  effect(() => {
    const at = props.index;
    if (view) props.rows.set(at, view);
    cleanup(() => {
      if (props.rows.get(at) === view) props.rows.delete(at);
    });
  });
  return (
    <View
      ref={(made: ViewRef) => {
        view = made;
        props.rows.set(untracked(() => props.index), made);
      }}
      class="pb-0.5"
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
  let list: ListRef | null = null;
  const rows = new Map<number, ViewRef>();
  const searching = computed(() => query().trim() !== "");
  const inside = focusWithin();
  registerRegion("sidebar", () => field?.focus(), inside.focused);
  const results = computed(() => searchSettings(query()));
  const at = () => Math.min(active(), results().length - 1);

  const change = (text: string) => {
    query.set(text);
    active.set(0);
    if (!untracked(searching)) list = null;
    else if (untracked(results).length > 0) list?.scrollToIndex({ index: 0, animated: false });
  };
  const open = (place: Place) => {
    if (place.search) keybindingSearch.set(place.search);
    if (place.id) reveal(place.page, place.id);
    else navigate({ name: "settings", page: place.page });
  };
  const move = (step: 1 | -1) => {
    const count = untracked(results).length;
    if (count === 0) return;
    const next = (untracked(at) + step + count) % count;
    active.set(next);
    if (list) void scrollToNearest(list, next, rows.get(next));
  };

  const keys = focusKeys({ up: () => move(-1), down: () => move(1), escape: () => change("") }, { repeat: true });

  effect(() => {
    // While a field has the focus, "/" is a letter.
    if (!editableFocus()) cleanup(keymap.bind("/", () => field?.focus(), { scope: "app" }));
    cleanup(keymap.bind("mod+f", () => field?.focus(), { scope: "app" }));
  });

  return (
    <View class="min-h-0 flex-1 gap-1" {...inside.handlers}>
      <View class="px-2 pb-1" {...keys}>
        <SearchInput
          size="sm"
          ref={(ref) => {
            field = ref;
          }}
          accessibilityLabel="Search settings"
          placeholder="Search"
          value={query()}
          onChange={change}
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
      <If
        when={searching()}
        else={
          <Scroll class="min-h-0 flex-1" contentClass="gap-0.5 px-2 pb-3">
            <Pages />
          </Scroll>
        }
      >
        <List
          keyboardShouldPersistTaps="handled"
          ref={(made: ListRef) => {
            list = made;
          }}
          class="min-h-0 flex-1"
          contentClass="px-2 pb-3"
          each={results()}
          keyExtractor={(place) => `${place.page}/${place.title}`}
          estimatedItemSize={52}
          accessibilityLabel="Settings search results"
          empty={() => (
            <Text class="px-2.5 py-2 text-sm text-sidebar-muted-foreground" accessibilityLiveRegion="polite">
              No settings found
            </Text>
          )}
        >
          {(place, index) => <Result place={place()} index={index()} active={index() === at()} rows={rows} onPress={() => open(place())} />}
        </List>
      </If>
    </View>
  );
}
