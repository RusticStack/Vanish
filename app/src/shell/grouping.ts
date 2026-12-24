// Which checkouts the sidebar shows as one project: the choice for all, and the rules of single ones.
import type { SidebarGrouping, SidebarGroupingRule } from "vanish-native";
import { setSetting, setting } from "./settings";

export const projectGrouping = (): { grouping: SidebarGrouping; groupingRules: SidebarGroupingRule[] } => {
  const mode = setting("sidebarProjectGroupingMode");
  return { grouping: mode === "repository_path" ? "repositoryPath" : mode, groupingRules: [...setting("sidebarProjectGroupingRules")] };
};

/** Null: the choice for all holds for this checkout again. */
export function setGroupingRule(checkout: string, grouping: SidebarGrouping | null) {
  const others = setting("sidebarProjectGroupingRules").filter((rule) => rule.checkout !== checkout);
  setSetting("sidebarProjectGroupingRules", grouping ? [...others, { checkout, grouping }] : others);
}
