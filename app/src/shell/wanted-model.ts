// The account and model a link asks for. The composer of that draft takes it as soon as it is there.
import { signal, untracked } from "nsh";
import type { NextModel } from "./next-model";

const wanted = signal<ReadonlyMap<string, NextModel>>(new Map());

/** `key` is the key of the draft. */
export const wantModel = (key: string, model: NextModel) => wanted.update((all) => new Map(all).set(key, model));

/** Reactive. */
export const wantedModel = (key: string) => wanted().get(key) ?? null;

export function modelTaken(key: string) {
  const rest = new Map(untracked(wanted));
  if (rest.delete(key)) wanted.set(rest);
}
