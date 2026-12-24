// What a computer is shown as: what the owner chose, what it takes itself for, or a guess.
import type { IconName, MenuEntry } from "../../../ui";
import { attempt } from "../accounts/parts";
import type { ConnectionsData, Machine, MachineIcon } from "./data";

export const machineIcons: Record<MachineIcon, { label: string; icon: IconName }> = {
  server: { label: "Server", icon: "server" },
  cloud: { label: "Cloud VM", icon: "cloud" },
  linux: { label: "Linux/WSL", icon: "linux" },
  desktop: { label: "Desktop", icon: "monitor" },
  laptop: { label: "Laptop", icon: "laptop" },
  "mac-mini": { label: "Mini PC", icon: "mini-pc" },
  "mac-studio": { label: "Workstation", icon: "workstation" },
};
const kinds = Object.keys(machineIcons) as MachineIcon[];

export const isMachineIcon = (name: string | null | undefined): name is MachineIcon => !!name && name in machineIcons;

/** Without a word from the owner or the computer itself. */
const guess = (machine: Machine): MachineIcon => ({ local: "desktop", tailscale: "laptop", ssh: "server", wsl: "linux" } as const)[machine.kind];

export const machineIcon = (machine: Machine): IconName =>
  !machine.icon && machine.os === "android" ? "smartphone" : machineIcons[machine.icon ?? machine.seenAs ?? guess(machine)].icon;

/** The line "Icon" of a computer's menu. */
export function iconEntry(machine: Machine, data: ConnectionsData): MenuEntry {
  const found = machine.seenAs ?? guess(machine);
  return {
    label: "Icon",
    icon: machineIcon(machine),
    items:
      machine.phase === "connected"
        ? kinds.map((kind) => ({
            label: machineIcons[kind].label,
            icon: machineIcons[kind].icon,
            checked: (machine.icon ?? found) === kind,
            detail: kind !== found ? undefined : machine.seenAs ? "detected" : "default",
            onSelect: () => void attempt("Could not change the icon", () => data.setIcon(machine.id, kind === found ? null : kind)),
          }))
        : [{ note: "Connect to this computer to change its icon." }],
  };
}
