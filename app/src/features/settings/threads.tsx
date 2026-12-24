// How threads start, sleep and settle, and which model writes their titles.
import { ModelRow } from "./models";
import { CataloguePage, type CustomRows } from "./page";
import { SnoozeRow } from "./snooze-row";

const custom: CustomRows = {
  "default-model": (entry) => <ModelRow entry={entry} none="Automatic" />,
  "fallback-model": (entry) => <ModelRow entry={entry} none="None" />,
  "text-generation-model": (entry) => <ModelRow entry={entry} writes />,
  "snooze-options": (entry) => <SnoozeRow entry={entry} />,
};

export const ThreadsPage = () => <CataloguePage page="threads" scoped="projects" custom={custom} />;
