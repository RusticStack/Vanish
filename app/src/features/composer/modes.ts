// Names and pictures of the choices a message goes out with.
import type { IconName } from "../../ui";
import type { InteractionMode, ModelSelection, ProviderInstance, RuntimeMode } from "./data";
import { optionValue, reasoningOption } from "./logic";

export const interactionModes: Record<InteractionMode, string> = { default: "Build", plan: "Plan" };

/** From the least to the most that the agent may do. */
export const runtimeModes: Record<RuntimeMode, { label: string; description: string; icon: IconName }> = {
  "approval-required": { label: "Supervised", description: "Ask before commands and file changes.", icon: "lock" },
  "auto-accept-edits": { label: "Auto-accept edits", description: "Approve edits, ask before other actions.", icon: "pen-line" },
  auto: { label: "Auto", description: "The agent approves routine actions and asks about others.", icon: "shield-check" },
  "full-access": { label: "Full access", description: "Allow commands and edits without asking.", icon: "shield-off" },
};

const ranks = Object.keys(runtimeModes);
/** Whether `mode` lets the agent do more than `than`. */
export const allowsMore = (mode: RuntimeMode, than: RuntimeMode) => ranks.indexOf(mode) > ranks.indexOf(than);

export const instanceOf = (providers: readonly ProviderInstance[], selection: ModelSelection | null) =>
  providers.find((instance) => instance.instanceId === selection?.instanceId);

export const modelOf = (providers: readonly ProviderInstance[], selection: ModelSelection | null) =>
  instanceOf(providers, selection)?.models.find((model) => model.slug === selection?.model);

/** What the button says behind the model's name: "High · 1M". `effort` is false where bars show it. */
export function optionsText(providers: readonly ProviderInstance[], selection: ModelSelection | null, effort: boolean): string {
  const model = modelOf(providers, selection);
  if (!model || !selection) return "";
  const parts: string[] = [];
  const reasoning = reasoningOption(model);
  for (const option of [effort ? reasoning : undefined, ...model.options.filter((other) => other !== reasoning)]) {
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

/** Levels that are no step of the scale, or lie above it: they keep their name. */
const NAMED = new Set(["ultracode", "max", "default", "auto", "ultra", "persistent"]);
const OFF = new Set(["off", "none"]);
const MAX_BARS = 7;

/** The effort as bars, one for each ordinary level and filled up to the chosen one. Null where only its name says it. */
export function effortBars(providers: readonly ProviderInstance[], selection: ModelSelection | null): { count: number; filled: number } | null {
  const option = selection && reasoningOption(modelOf(providers, selection));
  if (!option) return null;
  const value = optionValue(option, selection);
  const levels = option.choices.map((choice) => choice.id).filter((id) => !NAMED.has(id));
  if (OFF.has(levels.at(-1) ?? "")) levels.reverse();
  const steps = levels.filter((id) => !OFF.has(id));
  const at = levels.indexOf(value ?? "");
  if (at < 0 || levels.length < 2 || levels.length > MAX_BARS) return null;
  return { count: steps.length, filled: at + 1 - (levels.length - steps.length) };
}
