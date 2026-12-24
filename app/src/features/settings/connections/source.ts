// Where the pages get the computers from: Rust, or invented ones for tests and pictures.
import { Live } from "vanish-native";
import type { ConnectionsData } from "./data";
import { fixtureConnections } from "./fixture";
import { nativeConnections } from "./native";

// Made while the module loads: signals made in a component end with it.
let current: ConnectionsData = Live.fixtures() ? fixtureConnections() : nativeConnections();

/** Set before anything renders, by a test. */
export function provideConnections(data: ConnectionsData) {
  current = data;
}

export const connectionsData = () => current;
