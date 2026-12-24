// Pulling, how commits and pull requests are written, and the GitHub program.
import { computed } from "nsh";
import { serverBound, bind } from "./bound";
import type { Entry } from "./catalogue/types";
import { ChoiceControl, TextControl } from "./control";
import { GitHubSection } from "./github";
import { ModelRow } from "./models";
import { CataloguePage, type CustomRows } from "./page";
import { SettingRow } from "./row";
import { Target } from "./target";

const styles = [
  { value: "repo_conventions", label: "Repository conventions", description: "As in the project's history" },
  { value: "conventional_commits", label: "Conventional Commits", description: "feat:, fix: and so on, with short texts" },
  { value: "custom", label: "Custom instructions" },
];

function WritingStyleRow(props: { entry: Entry }) {
  const style = bind(props.entry);
  const custom = computed(() => style.value() === "custom");
  const instructions = serverBound("sourceControlWritingStyle.customInstructions");
  return (
    <SettingRow
      entry={props.entry}
      bound={style}
      below={
        custom() ? (
          <TextControl
            class="w-full"
            lines
            label="Custom commit and pull request instructions"
            placeholder="Keep commit subjects under 60 characters. Keep pull request descriptions short and plain."
            bound={instructions}
          />
        ) : null
      }
    >
      <ChoiceControl label={props.entry.title} choices={styles} bound={style} />
    </SettingRow>
  );
}

const rows: CustomRows = {
  "source-control-writing-style": (entry) => <WritingStyleRow entry={entry} />,
  "source-control-writer-model": (entry) => <ModelRow entry={entry} none="Text generation model" writes />,
};

export const SourceControlPage = () => <CataloguePage page="source-control" scoped="projects" custom={rows} before={<Target id="github"><GitHubSection /></Target>} />;
