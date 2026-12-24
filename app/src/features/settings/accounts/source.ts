// Where the pages get the accounts from: Rust, or invented ones for tests and pictures.
import { Live } from "vanish-native";
import type { AccountsData } from "./data";
import { fixtureAccounts } from "./fixture";
import { nativeAccounts } from "./native";

let current: AccountsData | null = null;

/** Set before anything renders, by a test. */
export function provideAccounts(data: AccountsData) {
  current = data;
}

export const accountsData = (): AccountsData => (current ??= Live.fixtures() ? fixtureAccounts() : nativeAccounts());
