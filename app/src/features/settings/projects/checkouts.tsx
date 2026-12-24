// Where a project is: its folder on each server, and which of them the sidebar shows as one project.
import { Text, View } from "nsh";
import type { ProjectCheckout, SidebarGrouping } from "vanish-native";
import { projectGrouping, setGroupingRule, setting } from "../../../shell/api";
import { Button, Select, SettingsGroup, SettingsRow } from "../../../ui";
import { serverName } from "../scope";

const modes: readonly { value: SidebarGrouping; label: string }[] = [
  { value: "repository", label: "Group by repository" },
  { value: "repositoryPath", label: "Group by folder in the repository" },
  { value: "separate", label: "Keep separate" },
];
const FOR_ALL = "all";

function RuleSelect(props: { checkout: ProjectCheckout }) {
  const own = () => setting("sidebarProjectGroupingRules").find((rule) => rule.checkout === props.checkout.checkout)?.grouping;
  const usual = () => modes.find((mode) => mode.value === projectGrouping().grouping)!.label;
  return (
    <Select
      size="compact"
      class="max-w-72"
      accessibilityLabel={`Grouping rule for ${props.checkout.path} on ${serverName(props.checkout.server)}`}
      value={own() ?? FOR_ALL}
      options={[{ value: FOR_ALL, label: `Default (${usual()})` }, ...modes]}
      onChange={(value) => setGroupingRule(props.checkout.checkout, value === FOR_ALL ? null : (value as SidebarGrouping))}
    />
  );
}

export const Checkouts = (props: { checkouts: readonly ProjectCheckout[]; onRemove: (checkout: ProjectCheckout) => void }) => (
  <SettingsGroup title="Checkouts" description="The grouping rule decides which checkouts the sidebar shows as one project. It is kept on this device.">
    <Each of={props.checkouts} key={(one) => one.checkout}>
      {(one) => (
        <SettingsRow title={serverName(one().server)} below={<Text class="font-mono text-xs text-muted-foreground select-text">{one().path}</Text>}>
          <View class="flex-row items-center gap-2">
            <RuleSelect checkout={one()} />
            <If when={props.checkouts.length > 1}>
              <Button variant="outline" size="sm" label="Remove" accessibilityLabel={`Remove the checkout ${one().path} on ${serverName(one().server)}`} onPress={() => props.onRemove(one())} />
            </If>
          </View>
        </SettingsRow>
      )}
    </Each>
  </SettingsGroup>
);
