// The message being written as a link that opens it elsewhere, and the model a link asked for.
import { effect, untracked } from "nsh";
import { PromptLinks } from "vanish-native";
import { attempt, registerCommands } from "../../shell/api";
import { copyPromptLink } from "../../shell/prompt-links";
import { modelTaken, wantedModel } from "../../shell/wanted-model";
import type { Composing, Target } from "./data";

export function usePromptLinks(options: { key: string; target: Target; data: Composing; text: () => string; mine: () => boolean }) {
  const { key, target, data, text } = options;
  effect(() => {
    const model = wantedModel(key);
    if (!model) return;
    untracked(() => {
      modelTaken(key);
      void attempt("Could not choose the model of the link", data.setSelection({ instanceId: model.instance, model: model.model, options: [] }));
    });
  });
  const written = () => text().trim() !== "";
  registerCommands(
    [
      { id: "composer.copyPromptLink", title: "Copy prompt link", icon: "link", keywords: ["share"], enabled: written, run: () => copyPromptLink(PromptLinks.write(untracked(text))) },
      {
        id: "composer.copyPromptLinkWithContext",
        title: "Copy prompt link with repo and model",
        icon: "link",
        keywords: ["share"],
        enabled: () => written() && target.projectId !== null,
        run: () => {
          const chosen = untracked(data.selection);
          copyPromptLink(PromptLinks.writeWith(untracked(text), target.server, target.projectId, chosen?.instanceId ?? null, chosen?.model ?? null));
        },
      },
    ],
    options.mine,
  );
}
