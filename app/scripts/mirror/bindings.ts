// Only the real app's nsh check sees both .nsh/types/vanish-native.d.ts and the stand-in.
import type * as Native from "vanish-native";
import type * as Stub from "./stub/vanish-native";

type Same<A, B> = [A, B] extends [B, A] ? true : false;
type Check<T extends true> = T;
type Base = "Live" | "Diagnostics" | "Threads" | "Projects" | "Connections";
type Feed = "keys" | "onChange" | "find" | "marked" | "dispose";

export type Bindings = [
  Check<Same<Exclude<keyof typeof Native, keyof typeof Stub>, never>>,
  Check<Same<Pick<typeof Native, Base>, Pick<typeof Stub, Base>>>,
  Check<Same<Pick<Native.ChatFeed, Feed>, Pick<Stub.ChatFeed, Feed>>>,
  Check<Same<Native.ChatRow["body"]["kind"], Stub.ChatRow["body"]["kind"]>>,
];

// A stale stand-in can still compile on its own. This one lost the asynchronous reply.
type Broken = Omit<Stub.ChatFeed, "find"> & { find(): void };
// @ts-expect-error The same comparison must reject the broken binding.
export type BrokenBinding = Check<Same<Pick<Native.ChatFeed, Feed>, Pick<Broken, Feed>>>;
