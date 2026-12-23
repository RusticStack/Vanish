// Where the pages get the computers from: invented ones until the client's are wired in.
import type { ConnectionsData } from "./data";
import { fixtureConnections } from "./fixture";

let current: ConnectionsData | null = null;

/** Set before anything renders, by the app or a test. */
export function provideConnections(data: ConnectionsData) {
  current = data;
}

export const connectionsData = (): ConnectionsData => (current ??= fixtureConnections());
