// Where the pages get the accounts from: Rust, or invented ones for tests and pictures.
import { Live } from "vanish-native";
import type { AccountsData } from "./data";
import { fixtureAccounts } from "./fixture";
import { nativeAccounts } from "./native";

// Made while the module loads: signals made in a component end with it.
let current: AccountsData = Live.fixtures() ? fixtureAccounts() : nativeAccounts();

/** Set before anything renders, by a test. */
export function provideAccounts(data: AccountsData) {
  current = data;
}

export const accountsData = () => current;
