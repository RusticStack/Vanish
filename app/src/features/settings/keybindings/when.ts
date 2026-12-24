// The "when" of a shortcut as a tree, so that it can be edited piece by piece.
// It reads and writes the same text as the server's keybindings.json.

export type When =
  | { type: "identifier"; name: string }
  | { type: "not"; node: When }
  | { type: "and" | "or"; left: When; right: When };

const MAX_DEPTH = 64;

/** Null for no condition, undefined when the text cannot be read. */
export function parseWhen(text: string): When | null | undefined {
  if (text.trim() === "") return null;
  const tokens = text.match(/&&|\|\||[!()]|[A-Za-z_][\w.-]*|\S/g) ?? [];
  let at = 0;
  const chain = (type: "and" | "or", token: string, part: (depth: number) => When | undefined) => (depth: number) => {
    let left = part(depth);
    while (left && tokens[at] === token) {
      at += 1;
      const right = part(depth);
      left = right && { type, left, right };
    }
    return left;
  };
  const unary = (depth: number): When | undefined => {
    if (depth > MAX_DEPTH) return undefined;
    const token = tokens[at++];
    if (token === "!") {
      const node = unary(depth + 1);
      return node && { type: "not", node };
    }
    if (token === "(") {
      const node = or(depth + 1);
      return tokens[at++] === ")" ? node : undefined;
    }
    return token && /^[A-Za-z_]/.test(token) ? { type: "identifier", name: token } : undefined;
  };
  const and = chain("and", "&&", unary);
  const or = chain("or", "||", and);
  const tree = or(0);
  return at === tokens.length ? tree : undefined;
}

export function whenText(node: When | null): string {
  if (!node) return "";
  if (node.type === "identifier") return node.name;
  if (node.type === "not") return `!${inner(node.node)}`;
  return `${inner(node.left)} ${node.type === "and" ? "&&" : "||"} ${inner(node.right)}`;
}

const inner = (node: When) => (node.type === "and" || node.type === "or" ? `(${whenText(node)})` : whenText(node));

/** The text in its one spelling, so that two can be compared; as it is when it cannot be read. */
export function sameWhen(text: string | null | undefined): string {
  const tree = parseWhen(text ?? "");
  return tree === undefined ? (text ?? "") : whenText(tree);
}

/** "a && b && c" as one list. */
export function parts(node: When, type: "and" | "or"): When[] {
  return node.type === type ? [...parts(node.left, type), ...parts(node.right, type)] : [node];
}

export function joined(nodes: readonly When[], type: "and" | "or"): When | null {
  return nodes.length === 0 ? null : nodes.slice(1).reduce<When>((left, right) => ({ type, left, right }), nodes[0]!);
}

/** What a rule can ask about, in plain words. */
export const facts: readonly { name: string; text: string }[] = [
  { name: "terminalFocus", text: "The keyboard is in the terminal" },
  { name: "terminalOpen", text: "The terminal is open" },
  { name: "previewFocus", text: "The keyboard is in the browser preview" },
  { name: "previewOpen", text: "The browser preview is open" },
  { name: "composerFocus", text: "The keyboard is in the message field" },
  { name: "composerEmpty", text: "The message field is empty" },
  { name: "editableFocus", text: "The keyboard is in any text field" },
  { name: "turnRunning", text: "The agent of this chat works" },
  { name: "draftThreadRoute", text: "A new chat is open that was not sent yet" },
  { name: "rightPanelOpen", text: "The right panel is open" },
  { name: "modelPickerOpen", text: "The model list is open" },
  { name: "usagePageOpen", text: "The usage page is open" },
  { name: "isDesktop", text: "In the desktop app: always true here" },
  { name: "isWeb", text: "In a browser: never true here" },
  { name: "isMac", text: "On a Mac" },
  { name: "true", text: "Always" },
  { name: "false", text: "Never" },
];

export function unknownFacts(node: When | null): string[] {
  if (!node) return [];
  if (node.type === "identifier") return facts.some((fact) => fact.name === node.name) ? [] : [node.name];
  if (node.type === "not") return unknownFacts(node.node);
  return [...new Set([...unknownFacts(node.left), ...unknownFacts(node.right)])];
}
