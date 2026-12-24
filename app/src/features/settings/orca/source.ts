// Where the page gets Orca's items from: invented ones until the server's import is wired in.
import type { OrcaData } from "./data";
import { fixtureOrca } from "./fixture";

let current: OrcaData | null = null;

/** Set before anything renders, by the app or a test. */
export function provideOrca(data: OrcaData) {
  current = data;
}

export const orcaData = (): OrcaData => (current ??= fixtureOrca());
