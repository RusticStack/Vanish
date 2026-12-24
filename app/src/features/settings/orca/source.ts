// Where the page gets Orca's items from: the server of this computer, or invented ones for tests and
// pictures.
import { Live } from "vanish-native";
import type { OrcaData } from "./data";
import { fixtureOrca } from "./fixture";
import { nativeOrca } from "./native";

// Made while the module loads: signals made in a component end with it.
let current: OrcaData = Live.fixtures() ? fixtureOrca() : nativeOrca();

/** Set before anything renders, by a test. */
export function provideOrca(data: OrcaData) {
  current = data;
}

export const orcaData = () => current;
