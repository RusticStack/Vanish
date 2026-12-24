// Updates, work in the background, and cleaning up.
import { navigate } from "../../shell/api";
import { Button } from "../../ui";
import { AutostartRow } from "./autostart";
import { BackgroundActivityRow } from "./background";
import { DeleteNowRow } from "./cleanup";
import { CataloguePage, type CustomRows } from "./page";
import { SettingRow } from "./row";

const custom: CustomRows = {
  "background-activity": (entry) => <BackgroundActivityRow entry={entry} />,
  autostart: (entry) => <AutostartRow entry={entry} />,
  "storage-delete-now": (entry) => <DeleteNowRow entry={entry} />,
  diagnostics: (entry) => (
    <SettingRow entry={entry}>
      <Button variant="outline" size="sm" label="View diagnostics" onPress={() => navigate({ name: "settings", page: "diagnostics" })} />
    </SettingRow>
  ),
};

export const MaintenancePage = () => <CataloguePage page="maintenance" scoped="servers" custom={custom} />;
