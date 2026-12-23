// Names and pictures of the choices a message goes out with.
import type { Provider } from "../../shell/api";
import type { IconName } from "../../ui";
import type { ModelSelection, ProviderInstance, RuntimeMode } from "./data";
import { optionValue, reasoningOption } from "./logic";

export const runtimeModes: Record<RuntimeMode, { label: string; description: string; icon: IconName }> = {
  "approval-required": { label: "Supervised", description: "Ask before commands and file changes.", icon: "lock" },
  "auto-accept-edits": { label: "Auto-accept edits", description: "Approve edits, ask before other actions.", icon: "pen-line" },
  auto: { label: "Auto", description: "The agent approves routine actions and asks about others.", icon: "shield-check" },
  "full-access": { label: "Full access", description: "Allow commands and edits without asking.", icon: "shield-off" },
};

export const providerNames: Record<Provider, string> = { claude: "Claude", codex: "Codex", antigravity: "Antigravity" };

export const instanceOf = (providers: readonly ProviderInstance[], selection: ModelSelection | null) =>
  providers.find((instance) => instance.instanceId === selection?.instanceId);

export const modelOf = (providers: readonly ProviderInstance[], selection: ModelSelection | null) =>
  instanceOf(providers, selection)?.models.find((model) => model.slug === selection?.model);

/** What the button says behind the model's name: "High · 1M". */
export function optionsText(providers: readonly ProviderInstance[], selection: ModelSelection | null): string {
  const model = modelOf(providers, selection);
  if (!model || !selection) return "";
  const parts: string[] = [];
  const reasoning = reasoningOption(model);
  for (const option of [reasoning, ...model.options.filter((other) => other !== reasoning)]) {
    if (!option) continue;
    const value = optionValue(option, selection);
    if (option.type === "boolean") {
      if (value === "true") parts.push(option.label);
    } else if (option === reasoning || value !== option.defaultValue) {
      const label = option.choices.find((choice) => choice.id === value)?.label;
      if (label) parts.push(label);
    }
  }
  return parts.join(" · ");
}
