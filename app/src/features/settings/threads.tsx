// How threads start, sleep and settle, and which model writes their titles.
import { serverBound } from "./bound";
import { ModelRow } from "./models";
import { CataloguePage, type CustomRows } from "./page";
import { SnoozeRow } from "./snooze-row";

const custom: CustomRows = {
  "default-model": (entry) => <ModelRow entry={entry} none="Automatic" />,
  "text-generation-model": (entry) => <ModelRow entry={entry} writes />,
  "snooze-options": (entry) => <SnoozeRow entry={entry} />,
};

export function ThreadsPage() {
  const groups = serverBound("threadGroupsEnabled");
  return <CataloguePage page="threads" scoped="projects" custom={custom} hidden={(entry) => entry.id === "thread-group-tint" && groups.value() !== true} />;
}
