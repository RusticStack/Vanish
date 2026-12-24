// Where worktrees go, what they start from, how their branches are named, and when they are removed.
import { bind, serverBound } from "./bound";
import type { Entry } from "./catalogue/types";
import { ChoiceControl } from "./control";
import { CataloguePage, type CustomRows } from "./page";
import { SettingRow } from "./row";

const modes = [
  { value: "static", label: "Static prefix", description: "A fixed prefix, then a short name" },
  { value: "semantic", label: "Semantic prefix", description: "feat/, fix/, refactor/ and so on" },
  { value: "custom", label: "Custom instructions", description: "Your instructions decide the whole name" },
];

function BranchNamingRow(props: { entry: Entry }) {
  const mode = bind(props.entry);
  const prefix = serverBound("branchNamePrefix");
  const instructions = serverBound("branchNameInstructions");
  return (
    <>
      <SettingRow entry={props.entry} bound={mode}>
        <ChoiceControl label={props.entry.title} choices={modes} bound={mode} />
      </SettingRow>
      <If when={mode.value() === "static"}>
        <SettingRow
          entry={{ id: "branch-prefix", title: "Branch prefix", description: "Put this before the name: the prefix “work” gives work/add-search. Empty means no prefix.", kind: "text", placeholder: "No prefix", server: "branchNamePrefix" }}
          bound={prefix}
        />
      </If>
      <If when={mode.value() === "custom"}>
        <SettingRow
          entry={{
            id: "branch-instructions",
            title: "Branch naming instructions",
            description: "Say how the model names a branch. It gives the whole name; nothing is added.",
            kind: "text",
            lines: true,
            placeholder: "Use my-name/ followed by the issue number and a short description.",
            server: "branchNameInstructions",
          }}
          bound={instructions}
        />
      </If>
    </>
  );
}

const custom: CustomRows = { "worktree-branch-naming": (entry) => <BranchNamingRow entry={entry} /> };

export const WorktreesPage = () => <CataloguePage page="worktrees" scoped="projects" custom={custom} />;
