// The settings of the phone: a list of pages, each opened on its own.
import { View } from "nsh";
import { SettingsContent } from "../../features/settings";
import { Icon, ListRow, ScrollArea, SectionHeader } from "../../ui";
import { navigate, type SettingsPage } from "../navigation";
import { settingsLabel, settingsNav } from "../settings-nav";
import { Slot } from "../Slot";
import { UpdateRow } from "../UpdateNotice";
import { Frame, Page } from "./page";

export function SettingsList() {
  return (
    <Frame title="Settings" onBack={null}>
      <ScrollArea contentClass="gap-6 px-4 pb-8 pt-5">
        <UpdateRow />
        <Each of={settingsNav} key={(group) => group.heading}>
          {(group) => (
            <View class="gap-1">
              <SectionHeader label={group().heading} accessory={<View />} />
              <View class="overflow-hidden rounded-2xl border border-border bg-card p-1">
                <Each of={group().items} key={(item) => item.page}>
                  {(item) => <ListRow title={item().label} icon={item().icon} trailing={<Icon name="chevron-right" size="sm" />} onPress={() => navigate({ name: "settings", page: item().page })} />}
                </Each>
              </View>
            </View>
          )}
        </Each>
      </ScrollArea>
    </Frame>
  );
}

export function SettingsPageView(props: { page: SettingsPage }) {
  return (
    <Page title={settingsLabel(props.page)}>
      <Slot name="Settings"><SettingsContent page={props.page} /></Slot>
    </Page>
  );
}
