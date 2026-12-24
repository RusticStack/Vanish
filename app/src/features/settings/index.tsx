// The settings pages, one file each, so that several can be built at once. The list of
// pages is the shell's (`settingsPages`); this map has one line per page.
import type { JSX } from "nsh";
import type { SettingsPage } from "../../shell/api";
import { GeneralPage } from "./general";
import { AppearancePage } from "./appearance";
import { ChatPage } from "./chat";
import { DiffsPage } from "./diffs";
import { KeybindingsPage } from "./keybindings";
import { SnapshotsPage } from "./snapshots";
import { ProvidersPage } from "./providers";
import { ToolsPage } from "./tools";
import { ThreadsPage } from "./threads";
import { BrowserPage } from "./browser";
import { DevicesPage } from "./devices";
import { ScheduledPage } from "./scheduled";
import { ProjectsPage } from "./projects";
import { SourceControlPage } from "./source-control";
import { WorktreesPage } from "./worktrees";
import { ConnectionsPage } from "./connections";
import { onPhone } from "../../ui";
import { ComputersPage, NoticesPage } from "../phone/pages";
import { OrcaPage } from "./orca";
import { SecretsPage } from "./secrets";
import { MaintenancePage } from "./maintenance";
import { LabsPage } from "./labs";
import { AboutPage } from "./about";
import { ArchivePage } from "./archive";
import { DiagnosticsPage } from "./diagnostics";
import { LicensesPage } from "./licenses";

export { SettingsActions } from "./Actions";

const pages: Record<SettingsPage, () => JSX.Element> = {
  general: GeneralPage,
  appearance: AppearancePage,
  chat: ChatPage,
  diffs: DiffsPage,
  keybindings: KeybindingsPage,
  snapshots: SnapshotsPage,
  providers: ProvidersPage,
  tools: ToolsPage,
  threads: ThreadsPage,
  browser: BrowserPage,
  devices: DevicesPage,
  scheduled: ScheduledPage,
  projects: ProjectsPage,
  "source-control": SourceControlPage,
  worktrees: WorktreesPage,
  notifications: NoticesPage,
  connections: onPhone() ? ComputersPage : ConnectionsPage,
  orca: OrcaPage,
  secrets: SecretsPage,
  maintenance: MaintenancePage,
  labs: LabsPage,
  about: AboutPage,
  archive: ArchivePage,
  diagnostics: DiagnosticsPage,
  licenses: LicensesPage,
};

export function SettingsContent(props: { page: SettingsPage }) {
  return (
    <Each of={[props.page]} key={(page) => page}>
      {(page) => {
        const Page = pages[page()];
        return <Page />;
      }}
    </Each>
  );
}
