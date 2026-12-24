// Where the page gets Orca's items from: invented ones until the server can move them.
import type { OrcaData } from "./data";
import { fixtureOrca } from "./fixture";

// Made while the module loads: signals made in a component end with it.
let current: OrcaData = fixtureOrca();

/** Set before anything renders, by a test. */
export function provideOrca(data: OrcaData) {
  current = data;
}

export const orcaData = () => current;
