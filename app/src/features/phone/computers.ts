// The computers this phone works with. Rust keeps them and their connections.
import { Computers, type ComputerProblem } from "vanish-native";
import { liveValue } from "../../shell/api";

export const computers = liveValue(Computers);

/** A phone without a computer has nothing to show. */
export const hasComputers = () => computers().computers.length > 0;

/** What a phone goes through to reach a computer, in this order. */
export const steps = ["This phone is online", "Tailscale is on", "The computer answers", "Vanish runs on it"] as const;

interface Words {
  /** Where on the way it ends. Before the first step: what was typed is wrong. */
  step: number;
  title: string;
  advice: string;
}

/** What stands in the way and what to do about it. */
export function explain({ problem, said }: { problem: ComputerProblem; said?: string | null }, host: string, port: string): Words {
  switch (problem) {
    case "address":
      return { step: -1, title: "That is not a name or an address", advice: "Enter the computer’s name in Tailscale, or its address that starts with 100." };
    case "noNetwork":
      return { step: 0, title: "This phone is offline", advice: "Turn on Wi-Fi or mobile data, then try again." };
    case "tailscaleOff":
      return { step: 1, title: "Tailscale is off on this phone", advice: "Open the Tailscale app and turn it on, then try again." };
    case "unknownName":
      return { step: 2, title: `No computer is called “${host}”`, advice: "Compare the name with the one in the Tailscale app, or use the address that starts with 100." };
    case "notTailscale":
      return { step: 2, title: `“${host}” is not in your Tailscale network`, advice: "Vanish only connects through Tailscale. Use the name or address the Tailscale app shows for your computer." };
    case "noAnswer":
      return { step: 2, title: `“${host}” does not answer`, advice: "It may be asleep, switched off, or without Tailscale right now." };
    case "noServer":
      return { step: 3, title: `Vanish is not running on “${host}”`, advice: `The computer answers, but nothing listens on port ${port}. Start Vanish there, or change the port.` };
    case "notVanish":
      return { step: 3, title: `Port ${port} belongs to another program`, advice: "Something answers there, and it is not Vanish. Change the port." };
    case "otherName":
      return { step: 3, title: `Vanish does not answer to “${host}”`, advice: "Use the computer’s name in the Tailscale app, or its address that starts with 100." };
    case "notLetIn":
      return { step: 3, title: "Vanish does not let this phone in", advice: said ?? "Both must belong to the same Tailscale user." };
  }
}
