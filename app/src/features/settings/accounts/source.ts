// Where the pages get the accounts from: invented ones until the server's are wired in.
import type { AccountsData } from "./data";
import { fixtureAccounts } from "./fixture";

let current: AccountsData | null = null;

/** Set before anything renders, by the app or a test. */
export function provideAccounts(data: AccountsData) {
  current = data;
}

export const accountsData = (): AccountsData => (current ??= fixtureAccounts());
