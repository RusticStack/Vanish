// How accounts, times and sizes are put into words.
import type { Provider } from "../../../shell/api";
import type { Account, AuthState, InstallState } from "./data";

/** The program behind a provider, as its vendor calls it. */
export const programNames: Record<Provider, string> = { claude: "Claude Code", codex: "Codex", antigravity: "Antigravity" };

/** What the vendor says about installing it. */
export const guides: Record<Provider, string> = {
  claude: "https://code.claude.com/docs/en/setup",
  codex: "https://developers.openai.com/codex/cli",
  antigravity: "https://antigravity.google/docs",
};

/** Versions of a number get a "v"; a date stays a date. */
export function versionLabel(version: string | null) {
  if (!version) return null;
  return /^\d+\.\d/.test(version) ? `v${version}` : version;
}

/** The account's state in a word or two; never by color alone. */
export function statusLabel(account: Account): string {
  if (!account.enabled) return "Off";
  if (account.status === "checking") return "Checking…";
  if (!account.installed) return "Not installed";
  if (account.auth.status === "unauthenticated") return "Not signed in";
  if (account.status === "error") return "Needs attention";
  if (account.auth.status === "authenticated") return "Signed in";
  return account.status === "ready" ? "Available" : "Sign-in not checked";
}

export type StatusTone = "ok" | "attention" | "quiet";

export function statusTone(account: Account): StatusTone {
  if (!account.enabled || account.status === "checking") return "quiet";
  if (!account.installed || account.auth.status === "unauthenticated" || account.status === "error") return "attention";
  return account.auth.status === "authenticated" || account.status === "ready" ? "ok" : "quiet";
}

/** Enough of an address to tell two accounts apart, and no more: the rest shows on a press. */
export function maskEmail(email: string) {
  const at = email.lastIndexOf("@");
  if (at < 1) return "•••";
  return `${email.slice(0, 1)}•••${email.slice(at)}`;
}

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

export function ago(time: number, now: number) {
  const past = Math.max(0, now - time);
  if (past < MINUTE) return "just now";
  if (past < HOUR) return `${Math.floor(past / MINUTE)}m ago`;
  if (past < DAY) return `${Math.floor(past / HOUR)}h ago`;
  return `${Math.floor(past / DAY)}d ago`;
}

function span(ms: number) {
  const minutes = Math.max(1, Math.round(ms / MINUTE));
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return minutes % 60 ? `${hours}h ${minutes % 60}m` : `${hours}h`;
  const days = Math.floor(hours / 24);
  return hours % 24 ? `${days}d ${hours % 24}h` : `${days}d`;
}

const weekdays = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const clock = (date: Date) => `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;

/** "today 16:40", "Friday 09:00", "12 Jan 09:00". */
export function moment(time: number, now: number) {
  const date = new Date(time);
  const today = new Date(now);
  const midnight = new Date(today.getFullYear(), today.getMonth(), today.getDate()).getTime();
  const days = Math.floor((time - midnight) / DAY);
  if (days === 0) return `today ${clock(date)}`;
  if (days === 1) return `tomorrow ${clock(date)}`;
  if (days > 1 && days < 7) return `${weekdays[date.getDay()]} ${clock(date)}`;
  return `${date.getDate()} ${months[date.getMonth()]} ${clock(date)}`;
}

export function resetText(time: number | null, now: number) {
  if (time === null) return null;
  if (time <= now) return "Resets now";
  return `Resets in ${span(time - now)}, ${moment(time, now)}`;
}

const megabytes = (bytes: number) => Math.round(bytes / 1_000_000);

export function programText(account: Account, state: InstallState): string {
  switch (state.phase) {
    case "downloading":
      if (state.totalBytes === null) return state.downloadedBytes ? `Downloading, ${megabytes(state.downloadedBytes)} MB so far` : "Downloading…";
      return `Downloading ${megabytes(state.downloadedBytes)} of ${megabytes(state.totalBytes)} MB`;
    case "extracting":
      return "Unpacking…";
    case "verifying":
      return "Checking that it runs…";
    case "failed":
      return state.message ?? "The installation stopped. Nothing was changed.";
    case "idle":
      if (account.installed) return account.version ? `Installed, ${versionLabel(account.version)}.` : "Installed.";
      if (account.status === "checking") return "Checking…";
      return account.canInstall ? "Not installed." : "Not found at the path in its program settings.";
  }
}

export const isInstalling = (state: InstallState) => state.phase === "downloading" || state.phase === "extracting" || state.phase === "verifying";
export const isSigningIn = (state: AuthState) => state.phase === "starting" || state.phase === "waiting" || state.phase === "verifying";
export const isWebAddress = (url: string) => /^https?:\/\/[^\s]+$/.test(url);
