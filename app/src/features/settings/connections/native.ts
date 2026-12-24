// The computers as Rust keeps them, in the shapes of data.ts.
import { computed, signal, untracked } from "nsh";
import { Machines, type MachineDiagnosis, type Machine as NativeMachine } from "vanish-native";
import { liveValue } from "../../../shell/live";
import type { ConnectionsData, Diagnosis, Machine } from "./data";
import { isMachineIcon } from "./machine-icon";

const diagnosis = ({ headline, hops, steps, facts }: MachineDiagnosis): Diagnosis => ({ headline, hops, steps, facts });

function machine({ weight: _, ...value }: NativeMachine): Machine {
  return {
    ...value,
    os: value.os === "windows" || value.os === "linux" || value.os === "android" ? value.os : "unknown",
    activity: value.activity ?? null,
    retryAt: value.retryAt ?? null,
    diagnosis: value.diagnosis ? diagnosis(value.diagnosis) : null,
    version: value.version ?? null,
    hint: value.hint ?? null,
    icon: isMachineIcon(value.icon) ? value.icon : null,
    seenAs: isMachineIcon(value.seenAs) ? value.seenAs : null,
  };
}

export function nativeConnections(): ConnectionsData {
  const list = liveValue(Machines);
  const refused = signal<string | null>(null);
  const machines = computed(() => list().machines.map(machine));
  const message = computed(() => list().error ?? (list().machines.length === 0 ? refused() : null));
  return {
    phase: () => (message() !== null ? "failed" : list().machines.length === 0 ? "loading" : "ready"),
    message,
    machines,
    tailscale: () => ({ phase: list().tailscale ?? "unknown", name: list().tailscaleName ?? null }),
    // Hidden while the server refuses agents it did not start itself. Worker M lets them in with the
    // header x-vanish-app; then this is `list().mcpUrl ?? null`.
    mcpUrl: () => null,
    loadBalancing: () => ({ enabled: list().loadBalancing, weights: Object.fromEntries(list().machines.map((item) => [item.id, item.weight])) }),
    prompts: () => list().prompts,

    refresh: async () => {
      try {
        await Machines.refresh();
        refused.set(null);
      } catch (error) {
        refused.set(error instanceof Error ? error.message : String(error));
        throw error;
      }
    },
    hosts: async () => (await Machines.hosts()).map((host) => ({ alias: host.alias, hostname: host.hostname, username: host.username ?? null, port: host.port ?? null, source: host.knownHost ? "known-hosts" : "ssh-config" })),
    probe: async ({ host, username, port }) => {
      const found = await Machines.probe(host, username, port);
      return { ...found, installed: found.installed ?? null, sameAs: found.sameAs ?? null };
    },
    addSsh: ({ host, username, port }, label) => Machines.addSsh(host, username, port, label),
    cancelProbe: () => Machines.cancelProbe(),
    setEnabled: (id, enabled) => Machines.setEnabled(id, enabled),
    setPinned: (id, pinned) => Machines.setPinned(id, pinned),
    rename: (id, label) => (untracked(machines).find((item) => item.id === id)?.kind === "local" ? Machines.renameThis(label) : Machines.rename(id, label)),
    setIcon: (id, icon) => Machines.setIcon(id, icon),
    retry: (id) => Machines.retry(id),
    update: (id) => Machines.update(id),
    stop: (id) => Machines.stop(id),
    remove: (id, uninstall) => Machines.remove(id, uninstall),
    setLoadBalancing: async ({ enabled, weights }) => {
      if (enabled !== undefined) await Machines.setLoadBalancing(enabled);
      const now = new Map(untracked(list).machines.map((item) => [item.id, item.weight]));
      for (const [id, weight] of Object.entries(weights ?? {})) if (now.get(id) !== weight) await Machines.setWeight(id, weight);
    },
    answer: (prompt, text) => Machines.answer(prompt, text),
    cancel: (prompt) => Machines.dismiss(prompt),
  };
}
