// Where the pages get the computers from: invented ones until the module `Machines` is there.
import type { ConnectionsData } from "./data";
import { fixtureConnections } from "./fixture";

// Made while the module loads: signals made in a component end with it.
let current: ConnectionsData = fixtureConnections();

/** Set before anything renders, by a test. */
export function provideConnections(data: ConnectionsData) {
  current = data;
}

export const connectionsData = () => current;
