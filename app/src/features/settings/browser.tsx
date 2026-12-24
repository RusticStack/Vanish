// The browser that runs on the servers: who may use it, how its tabs start, and its profiles.
import { signal, Text, untracked, View } from "nsh";
import { Browser, type BrowserProfileRow } from "vanish-native";
import {
  attempt,
  browserProfiles,
  client,
  confirm,
  DEFAULT_PROFILE,
  deviceDefaults,
  firstBrowserProfile,
  PageSizeFields,
  pageSizeOf,
  pageSizeOption,
  pageSizeOptions,
  setSetting,
  setting,
  turnedPage,
} from "../../shell/api";
import { Badge, Button, Input, Menu, Select } from "../../ui";
import type { Bound } from "./bound";
import type { Entry } from "./catalogue/types";
import { CataloguePage, type CustomRows } from "./page";
import { SettingRow } from "./row";

const LIMIT = 24;
const LONGEST = 48;
const FILL = "fill";
/** What "Responsive" starts with. */
const FREE = { width: 1024, height: 768 };

const kept = (key: "browserDefaultViewport" | "browserCustomSearchUrl"): Bound => ({
  value: () => setting(key),
  changed: () => setting(key) !== deviceDefaults[key],
  set: (value) => setSetting(key, value as never),
  reset: () => setSetting(key, deviceDefaults[key]),
  locked: () => false,
  server: () => null,
  kept: "device",
});

function ViewportRow(props: { entry: Entry }) {
  const size = () => setting("browserDefaultViewport");
  const choose = (option: string) => setSetting("browserDefaultViewport", option === FILL ? null : pageSizeOf(option, untracked(size) ?? FREE));
  return (
    <SettingRow
      entry={props.entry}
      bound={kept("browserDefaultViewport")}
      below={
        <If when={size()}>
          {(size) => (
            <View class="flex-row items-center gap-2">
              <PageSizeFields size={size()} name="Default viewport" onChange={(next) => setSetting("browserDefaultViewport", next)} />
              <Button variant="ghost" size="icon-sm" icon="rotate-cw" accessibilityLabel="Rotate default viewport" hint="Rotate" onPress={() => setSetting("browserDefaultViewport", turnedPage(size()))} />
            </View>
          )}
        </If>
      }
    >
      <Select
        class="w-60"
        accessibilityLabel={props.entry.title}
        options={[{ value: FILL, label: "Fill panel" }, ...pageSizeOptions]}
        value={size() ? pageSizeOption(size()!) : FILL}
        onChange={choose}
      />
    </SettingRow>
  );
}

function SearchRow(props: { entry: Entry }) {
  const typed = signal<string | null>(null);
  const now = () => typed() ?? setting("browserCustomSearchUrl");
  const wrong = () => now() !== "" && !Browser.canSearch(now());
  const commit = () => {
    const text = untracked(typed)?.trim();
    if (text === undefined || (text !== "" && !Browser.canSearch(text))) return;
    typed.set(null);
    setSetting("browserCustomSearchUrl", text);
  };
  return (
    <SettingRow
      entry={props.entry}
      bound={kept("browserCustomSearchUrl")}
      description={wrong() ? "Enter an http or https URL with %s in its path or query." : undefined}
    >
      <Input class="w-60" size="sm" accessibilityLabel={props.entry.title} placeholder="https://example.com/search?q=%s" value={now()} invalid={wrong()} onChange={typed.set} onSubmit={commit} onBlur={commit} />
    </SettingRow>
  );
}

function change(edit: (own: readonly BrowserProfileRow[]) => readonly BrowserProfileRow[]) {
  setSetting("browserProfiles", edit(untracked(() => setting("browserProfiles"))));
}

function addProfile() {
  const taken = new Set(untracked(browserProfiles).map((profile) => profile.name));
  let name = "New profile";
  for (let number = 2; taken.has(name); number++) name = `New profile ${number}`;
  change((own) => [...own, { id: `profile-${crypto.randomUUID()}`, name, incognito: false }]);
}

/** On every server there is, since each has a browser of its own. */
const forgetData = async (profile: string) => {
  const servers = untracked(() => client().connections()).filter((connection) => connection.connected);
  await Promise.all(servers.map((connection) => Browser.clearProfile(connection.server, profile)));
};

function ProfileName(props: { profile: BrowserProfileRow }) {
  const typed = signal<string | null>(null);
  const commit = () => {
    const name = untracked(typed)?.trim().slice(0, LONGEST);
    typed.set(null);
    if (name) change((own) => own.map((profile) => (profile.id === props.profile.id ? { ...profile, name } : profile)));
  };
  return (
    <Input
      class="min-w-0 max-w-56 flex-1"
      size="sm"
      accessibilityLabel={`Rename ${props.profile.name}`}
      value={typed() ?? props.profile.name}
      onChange={(text) => typed.set(text.slice(0, LONGEST))}
      onSubmit={commit}
      onBlur={commit}
      onKeyDown={(key) => {
        if (key === "Escape") typed.set(null);
      }}
    />
  );
}

function Profiles() {
  const reachable = () => client().connections().some((connection) => connection.connected);
  const clear = async (profile: BrowserProfileRow) => {
    const sure = await confirm({
      title: `Clear “${profile.name}”'s cookies and cache?`,
      description: "You are signed out of its sites. Browser tabs open in this profile close now.",
      confirmLabel: "Clear data",
      destructive: true,
    });
    if (sure) await attempt("Could not clear the profile's data", forgetData(profile.id));
  };
  const remove = async (profile: BrowserProfileRow) => {
    const sure = await confirm({
      title: `Remove “${profile.name}”?`,
      description: "Its cookies and logins are deleted. Browser tabs open in this profile close now.",
      confirmLabel: "Remove profile",
      destructive: true,
    });
    // Its name goes only with its data, so that nothing is left behind unseen.
    if (!sure || !(await attempt("Profile data could not be deleted. Try again.", forgetData(profile.id)))) return;
    if (untracked(() => setting("browserDefaultProfileId")) === profile.id) setSetting("browserDefaultProfileId", DEFAULT_PROFILE);
    change((own) => own.filter((item) => item.id !== profile.id));
  };
  return (
    <View class="overflow-hidden rounded-lg border border-border">
      <Each of={browserProfiles().filter((profile) => !profile.incognito)} key={(profile) => profile.id}>
        {(profile, index) => (
          <View class={index() > 0 ? "min-h-10 flex-row items-center gap-3 border-t border-border px-3 py-1" : "min-h-10 flex-row items-center gap-3 px-3 py-1"}>
            <View class="min-w-0 flex-1 flex-row items-center gap-2">
              <If when={profile().id === DEFAULT_PROFILE} else={<ProfileName profile={profile()} />}>
                <Text class="text-sm text-foreground">{profile().name}</Text>
              </If>
              <If when={profile().id === firstBrowserProfile()}>
                <Badge label="For new tabs" variant="secondary" size="sm" />
              </If>
            </View>
            <Menu
              align="end"
              trigger={<Button variant="ghost-muted" size="icon-xs" icon="ellipsis" accessibilityLabel={`${profile().name} options`} />}
              items={[
                { label: "Use for new tabs", disabled: profile().id === firstBrowserProfile(), onSelect: () => setSetting("browserDefaultProfileId", profile().id) },
                { label: "Clear cookies and cache", disabled: !reachable(), onSelect: () => void clear(profile()) },
                profile().id !== DEFAULT_PROFILE && "separator",
                profile().id !== DEFAULT_PROFILE && { label: "Remove", destructive: true, disabled: !reachable(), onSelect: () => void remove(profile()) },
              ]}
            />
          </View>
        )}
      </Each>
    </View>
  );
}

const custom: CustomRows = {
  "browser-profiles": (entry) => (
    <SettingRow entry={entry} below={<Profiles />}>
      <Button
        variant="outline"
        size="sm"
        icon="plus"
        label="Add profile"
        disabled={setting("browserProfiles").length >= LIMIT}
        hint={setting("browserProfiles").length >= LIMIT ? "You've reached the profile limit" : undefined}
        onPress={addProfile}
      />
    </SettingRow>
  ),
  "browser-custom-search-url": (entry) => <SearchRow entry={entry} />,
  "browser-default-viewport": (entry) => <ViewportRow entry={entry} />,
};

export const BrowserPage = () => <CataloguePage page="browser" custom={custom} hidden={(entry) => entry.id === "browser-custom-search-url" && setting("browserSearchEngine") !== "custom"} />;
