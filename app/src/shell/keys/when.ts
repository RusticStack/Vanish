// The "when" language of shortcuts: identifiers with !, &&, || and parentheses.

export type When = (context: (name: string) => boolean) => boolean;

const MAX_DEPTH = 64;

/** Compiles an expression; null when it cannot be read, which makes its rule never apply. */
export function parseWhen(expression: string): When | null {
  const tokens = expression.match(/\s*(&&|\|\||[!()]|[A-Za-z_][\w.-]*|\S)/g)?.map((token) => token.trim()) ?? [];
  let at = 0;
  let depth = 0;
  const or = (): When | null => {
    let left = and();
    while (left && tokens[at] === "||") {
      at++;
      const a = left;
      const b = and();
      left = b && ((context) => a(context) || b(context));
    }
    return left;
  };
  const and = (): When | null => {
    let left = unary();
    while (left && tokens[at] === "&&") {
      at++;
      const a = left;
      const b = unary();
      left = b && ((context) => a(context) && b(context));
    }
    return left;
  };
  const unary = (): When | null => {
    if (++depth > MAX_DEPTH) return null;
    const token = tokens[at++];
    let node: When | null = null;
    if (token === "!") {
      const inner = unary();
      node = inner && ((context) => !inner(context));
    } else if (token === "(") {
      const inner = or();
      node = tokens[at++] === ")" ? inner : null;
    } else if (token === "true" || token === "false") {
      node = () => token === "true";
    } else if (token && /^[A-Za-z_]/.test(token)) {
      node = (context) => context(token);
    }
    depth--;
    return node;
  };
  const node = or();
  return at === tokens.length ? node : null;
}
