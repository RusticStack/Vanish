// Only the real app's nsh check sees both .nsh/types/vanish-native.d.ts and the stand-in.
import type * as Native from "vanish-native";
import type * as Stub from "./stub/vanish-native";

type Same<A, B> = [A, B] extends [B, A] ? true : false;
type Check<T extends true> = T;
type Assignable<T, U extends T> = U;
type Base = "Live" | "Diagnostics" | "Threads" | "Projects" | "Connections";
type Feed = "keys" | "onChange" | "find" | "marked" | "dispose";
type SidebarFeed = "projects" | "project" | "onProjects" | "jump" | "step" | "focus" | "threadRange";
type ComposerChanges = Extract<keyof Stub.Composer, `on${string}`>;
type DraftText = "edit" | "lineStart" | "wordStart" | "read" | "dispose";
type Push = "address" | "proceed" | "dispose";
type Matches = "find" | "cancelFind" | "hitsIn" | "hit";
type Remotes = "now" | "onChange" | "branch" | "refresh" | "save" | "rescue" | "download" | "dispose";

export type Bindings = [
  Check<Same<Exclude<keyof typeof Native, keyof typeof Stub>, never>>,
  Check<Same<Pick<typeof Native, Base>, Pick<typeof Stub, Base>>>,
  Assignable<Pick<typeof Native.Sidebar, SidebarFeed>, Pick<typeof Stub.Sidebar, SidebarFeed>>,
  Assignable<Pick<typeof Stub.Sidebar, SidebarFeed>, Pick<typeof Native.Sidebar, SidebarFeed>>,
  Assignable<Pick<Native.ChatFeed, Feed>, Pick<Stub.ChatFeed, Feed>>,
  Assignable<Pick<Stub.ChatFeed, Feed>, Pick<Native.ChatFeed, Feed>>,
  Check<Same<Pick<Native.Composer, ComposerChanges>, Pick<Stub.Composer, ComposerChanges>>>,
  Check<Same<Native.ComposerFiles["onAttachments"], Stub.ComposerFiles["onAttachments"]>>,
  Assignable<Pick<Native.ComposerText, DraftText>, Pick<Stub.ComposerText, DraftText>>,
  Assignable<Pick<Stub.ComposerText, DraftText>, Pick<Native.ComposerText, DraftText>>,
  Assignable<Pick<Native.GitPush, Push>, Pick<Stub.GitPush, Push>>,
  Assignable<Pick<Stub.GitPush, Push>, Pick<Native.GitPush, Push>>,
  Assignable<Pick<Native.Comparison, Matches>, Pick<Stub.Comparison, Matches>>,
  Assignable<Pick<Stub.Comparison, Matches>, Pick<Native.Comparison, Matches>>,
  Assignable<Pick<Native.GitRemotes, Remotes>, Pick<Stub.GitRemotes, Remotes>>,
  Assignable<Pick<Stub.GitRemotes, Remotes>, Pick<Native.GitRemotes, Remotes>>,
  Check<Same<Native.OpenFile["edit"], Stub.OpenFile["edit"]>>,
  Check<Same<Native.ChatRow["body"]["kind"], Stub.ChatRow["body"]["kind"]>>,
];

// A stale stand-in can still compile on its own. This one lost the asynchronous reply.
type Broken = Omit<Stub.ChatFeed, "find"> & { find(): void };
// @ts-expect-error The same comparison must reject the broken binding.
export type BrokenBinding = Assignable<Pick<Native.ChatFeed, Feed>, Pick<Broken, Feed>>;
