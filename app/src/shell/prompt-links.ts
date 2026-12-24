// Links that open a chat with a text to look over: `vanish://new?prompt=…`. Nothing is sent and no
// setting is changed; the text waits in the message field.
import { PromptLinks, type LinkText, type OpenedLink } from "vanish-native";
import { toast } from "../ui";
import { chatKey, client, type ChatRef } from "./client";
import { draftKey } from "./contexts";
import { copyReference } from "./copy";
import { readDraft, setDraft } from "./drafts";
import { parseLink } from "./links";
import { currentChat, navigate, type Route } from "./navigation";
import { askForPullRequest, askToClone, type AddedProject } from "./projects";
import { startNewChat } from "./unsent";
import { wantModel } from "./wanted-model";

async function place(key: string, { text, hidden }: LinkText, notes: readonly string[]) {
  if (hidden > 0) {
    toast({
      type: "warning",
      title: "This prompt had hidden characters, it may be malicious",
      description: `Vanish took out ${hidden === 1 ? "1 hidden character" : `${hidden} hidden characters`}. Read the prompt before you send it.`,
      timeout: 0,
    });
  }
  const put = () => {
    setDraft(key, text);
    toast({ type: "info", title: "Prompt added from a link", description: ["Read it before you send.", ...notes].join(" ") });
  };
  const before = await readDraft(key);
  if (!before.trim() || before === text) return put();
  toast({
    type: "info",
    title: "Linked prompt ready",
    description: "This thread already has a draft. Replace it with the linked prompt?",
    timeout: 0,
    actions: [{ label: "Replace draft", onPress: put }],
  });
}

/** Puts the text and the model of a link into the message of a chat, or of a new one. */
function fill(server: string, key: string, link: OpenedLink) {
  const notes: string[] = [];
  if (link.provider != null) {
    const found = PromptLinks.model(server, link.provider, link.model ?? null);
    if (found) wantModel(key, { instance: found.instance, model: found.model });
    if (!found) notes.push(`The link asks for ${link.provider}, which cannot be used here, so your usual model is chosen.`);
    else if (!found.exact) notes.push(`${link.model} is not available, so another model is chosen.`);
  }
  if (link.prompt != null) void place(key, { text: link.prompt, hidden: link.hidden }, notes);
}

function begin(server: string, projectId: string | null, link: OpenedLink) {
  void startNewChat({ server, projectId }, () => fill(server, draftKey({ chat: null, server, projectId }), link));
}

/** Where a chat without a project starts. */
const usualServer = () => currentChat()?.server ?? client().connections()[0]?.server ?? "local";

function openNew(link: OpenedLink, open: (to: Route) => void) {
  const { chat, project, pullRequest, repository, repositoryUrl } = link;
  if (chat) {
    const to = { server: chat.server, thread: chat.id };
    open({ name: "chat", chat: to });
    return fill(to.server, chatKey(to), link);
  }
  const start = (at: AddedProject) => {
    if (pullRequest == null) return begin(at.server, at.projectId, link);
    askForPullRequest(at, `${repositoryUrl}/pull/${pullRequest}`, (begun) => fill(begun.server, draftKey({ chat: null, ...begun }), link));
  };
  if (project) return start({ server: project.server, projectId: project.id });
  if (repository == null || repositoryUrl == null) return begin(usualServer(), null, link);
  const bare = { label: "Start without a project", onPress: () => begin(usualServer(), null, link) };
  toast({
    type: "info",
    title: `No project has ${repository}`,
    description: "Clone it to start there.",
    timeout: 0,
    actions: [{ label: "Clone…", onPress: () => askToClone(repositoryUrl, start) }, ...(pullRequest == null ? [bare] : [])],
  });
}

const refused = (error: unknown) =>
  toast({ type: "error", title: "Could not open the link", description: error instanceof Error ? error.message : String(error) });

/** A link to a chat can carry a text for it. */
function addPrompt(chat: ChatRef, query: string) {
  const prompt = PromptLinks.readPrompt(query);
  if (prompt) void place(chatKey(chat), prompt, []);
}

/** Copies a link that opens a new chat with this text. */
export function copyPromptLink(link: string | null | undefined) {
  if (link) void copyReference(link, "Prompt link");
  else toast({ type: "error", title: "This prompt is too long for a link" });
}

/** Opens one of Vanish's own links; false when it is none. */
export function openVanishLink(url: string, open: (to: Route) => void = navigate): boolean {
  const at = url.indexOf("?");
  const address = at < 0 ? url : url.slice(0, at);
  const query = at < 0 ? "" : url.slice(at + 1);
  const isNew = /^vanish:\/\/new\/?$/.test(address);
  const to = isNew ? null : parseLink(address);
  if (!isNew && !to) return false;
  if (to) open(to);
  try {
    if (isNew) openNew(PromptLinks.read(query), open);
    else if (to?.name === "chat") addPrompt(to.chat, query);
  } catch (error) {
    refused(error);
  }
  return true;
}
