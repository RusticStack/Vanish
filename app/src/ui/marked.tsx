import { Text } from "nsh";

/** Letters at `hits`, or the ranges, stand out in a line of text. */
export function Marked(props: { text: string; class?: string; hits?: readonly number[]; ranges?: readonly { start: number; end: number }[]; markClass?: string }) {
  const parts = () => {
    const ranges = props.ranges ?? joined(props.hits ?? []);
    const all: { text: string; mark: boolean }[] = [];
    let from = 0;
    for (const { start, end } of ranges) {
      if (start < from || end > props.text.length) continue;
      if (start > from) all.push({ text: props.text.slice(from, start), mark: false });
      all.push({ text: props.text.slice(start, end), mark: true });
      from = end;
    }
    if (from < props.text.length || all.length === 0) all.push({ text: props.text.slice(from), mark: false });
    return all;
  };
  return (
    <Text class={props.class}>
      {parts().map((part) => (part.mark ? <Text class={props.markClass ?? "font-bold text-foreground"}>{part.text}</Text> : part.text))}
    </Text>
  );
}

function joined(hits: readonly number[]) {
  const ranges: { start: number; end: number }[] = [];
  for (const hit of hits) {
    const last = ranges.at(-1);
    if (last?.end === hit) last.end++;
    else ranges.push({ start: hit, end: hit + 1 });
  }
  return ranges;
}
