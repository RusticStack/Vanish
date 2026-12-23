// Records what the TypeScript fold does with generated and typical command output.
//   node record.mjs [out.jsonl.gz] [random cases] [seed]
// VANISH_PORT names the checkout holding packages/shared/src/terminalOutput.ts.
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { gzipSync } from "node:zlib";

const port = process.env.VANISH_PORT ?? "C:/Projects/Vanish-port";
const ts = await import(pathToFileURL(`${port}/packages/shared/src/terminalOutput.ts`).href);

const [out = fileURLToPath(new URL("../fixtures/terminal_output.jsonl.gz", import.meta.url))] =
  process.argv.slice(2);
const randomCases = Number(process.argv[3] ?? 300);
let seed = Number(process.argv[4] ?? 1);

function random(limit) {
  // mulberry32
  seed = (seed + 0x6d2b79f5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) % limit;
}
const pick = (list) => list[random(list.length)];
const times = (count, make) => Array.from({ length: count }, (_, i) => make(i));

const E = "\u001b";
const CSI = `${E}[`;

const DEFAULT_MAX = ts.TERMINAL_OUTPUT_TAIL_CHARS;

function fold(chunks, max) {
  let state = ts.EMPTY_TERMINAL_OUTPUT;
  for (const chunk of chunks) state = ts.appendTerminalOutput(state, chunk, max);
  return state;
}
const result = (state) => [state.text, state.truncated, ts.terminalOutputResumeText(state)];

const records = [];

function record(name, chunks, max = DEFAULT_MAX, { steps = false } = {}) {
  const entry = { kind: "fold", name, max, chunks };
  if (steps) {
    let state = ts.EMPTY_TERMINAL_OUTPUT;
    entry.steps = chunks.map((chunk) => {
      state = ts.appendTerminalOutput(state, chunk, max);
      return result(state);
    });
  } else {
    entry.result = result(fold(chunks, max));
  }
  records.push(entry);
}

/** The input cut in two at every code point, with an optional chunk after. */
function splits(name, input, max = DEFAULT_MAX, after = []) {
  const results = [];
  const seen = new Map();
  const bySplit = [];
  const characters = [...input];
  for (let cut = 0; cut <= characters.length; cut += 1) {
    const chunks = [characters.slice(0, cut).join(""), characters.slice(cut).join(""), ...after];
    const value = result(fold(chunks, max));
    const key = JSON.stringify(value);
    if (!seen.has(key)) {
      seen.set(key, results.length);
      results.push(value);
    }
    bySplit.push(seen.get(key));
  }
  records.push({ kind: "splits", name, max, input, after, results, bySplit });
}

const color = () =>
  pick([
    () => `${30 + random(8)}`,
    () => `${90 + random(8)}`,
    () => `${40 + random(8)}`,
    () => `${100 + random(8)}`,
    () => `38;5;${random(256)}`,
    () => `48;5;${random(256)}`,
    () => `38;2;${random(256)};${random(256)};${random(256)}`,
    () => `48;2;${random(256)};${random(256)};${random(256)}`,
    () => `38:5:${random(256)}`,
    () => `38:2::${random(256)}:${random(256)}:${random(256)}`,
    () => `48:2:${random(256)}:${random(256)}:${random(256)}`,
    () => `58;5;${random(256)}`,
  ])();
const attribute = () => pick(["1", "2", "3", "4", "7", "9", "22", "23", "24", "27", "29", "39", "49", "0", "", "4:3", "4:0"]);
const sgr = () => `${CSI}${times(1 + random(3), () => (random(2) ? color() : attribute())).join(";")}m`;

const WORDS = [
  "a", "ok", "FAIL", "PASS", "src/main.rs", "warning:", "  ", " ", "=", "x".repeat(30),
  "é", "e\u0301", "\u0301", "\u0300\u0302", "进度", "完", "ＡＢ", "한글", "😀", "👍", "🏽",
  "👍🏽", "☝", "☝\ufe0f", "👨\u200d👩\u200d👧", "🇺", "🇸", "🇺🇸", "✓", "✅", "✗", "⠋", "█", "─│", "→", "\u200b",
];

const token = () =>
  pick([
    () => pick(WORDS),
    () => pick(WORDS),
    () => pick(WORDS),
    () => pick(WORDS),
    () => "\n",
    () => "\n",
    () => "\r\n",
    () => "\r",
    () => "\t",
    () => "\b",
    sgr,
    sgr,
    () => `${CSI}${pick(["", "0", "1", "2", "3", "5", "12", "70", "200"])}${pick([..."ABCDEFGaedIZbXK@PMLJSTsu`"])}`,
    () => `${CSI}${1 + random(8)};${1 + random(30)}${pick(["H", "f"])}`,
    () => `${CSI}${random(4)}${pick(["J", "K"])}`,
    () => pick([`${E}7`, `${E}8`, `${E}M`, `${E}D`, `${E}E`, `${E}c`, `${E}(B`, `${E}#8`, `${E}=`, `${E}>`]),
    () => pick([`${E}]0;title\u0007`, `${E}]8;;http://x${E}\\link${E}]8;;${E}\\`, `${E}P1$r${E}\\`, `${E}_app${E}\\`]),
    () => pick([`${CSI}?25l`, `${CSI}?25h`, `${CSI}>c`, `${CSI}1 q`]),
    // Broken and hostile pieces.
    () => pick([E, CSI, `${E}]`, `${CSI}3`, `${E}#`, `${E}\0`, "\0", "\u0007", "\u000b", "\u000c", "\u007f", "\u0001", "\u0018", "\u001a"]),
    () => pick(["\u0084", "\u0085", "\u008d", "\u0090", "\u0098", "\u009b", "\u009c", "\u009d", "\u009e", "\u009f", "\u0080"]),
  ])();

/** Cuts at random code points, never inside one. */
function chunked(input) {
  const characters = [...input];
  const chunks = [];
  for (let at = 0; at < characters.length; ) {
    const size = 1 + random(pick([1, 3, 12, 60, 400]));
    chunks.push(characters.slice(at, at + size).join(""));
    at += size;
  }
  return chunks;
}

const MAXES = [1, 3, 8, 17, 40, 120, 500, 4096, DEFAULT_MAX, DEFAULT_MAX];

// RECORD_TOKENS makes long sessions for a wider run than the committed fixture.
const SIZES = process.env.RECORD_TOKENS ? [Number(process.env.RECORD_TOKENS)] : [4, 20, 80];
for (let i = 0; i < randomCases; i += 1) {
  const max = pick(MAXES);
  const input = times(1 + random(pick(SIZES)), token).join("");
  record(`random ${i}`, chunked(input), max, { steps: i % 4 === 0 });
}
// Plain lines take a fast path, so give it its own runs.
for (let i = 0; i < Math.ceil(randomCases / 10); i += 1) {
  const max = pick(MAXES);
  const lines = () =>
    times(1 + random(pick([3, 70, 200])), () =>
      times(random(5), () => pick([...WORDS, "\t", "\t"])).join("") + pick(["\n", "\n", "\r\n"]),
    ).join("");
  record(`plain ${i}`, times(1 + random(4), () => lines() + (random(2) ? pick(WORDS) : "")), max);
}

// Typical output.
const bar = (percent) =>
  `${CSI}1m${CSI}36m    Building${CSI}0m [${"=".repeat(percent / 5)}>${" ".repeat(20 - percent / 5)}] ${percent}/100`;
record(
  "progress bar",
  times(21, (i) => `${bar(i * 5)}\r`).concat([`${CSI}K${CSI}32mFinished${CSI}0m\n`]),
  DEFAULT_MAX,
  { steps: true },
);
record(
  "cargo",
  times(40, (i) =>
    [
      `${CSI}0m${CSI}1m${CSI}32m   Compiling${CSI}0m crate-${i} v0.${i}.0\n`,
      i % 7 === 3
        ? `${CSI}1m${CSI}33mwarning${CSI}0m${CSI}1m: unused variable: \`x\`${CSI}0m\n ${CSI}1m${CSI}34m--> ${CSI}0msrc/lib.rs:${i}:9\n  ${CSI}1m${CSI}34m|${CSI}0m\n`
        : "",
      `${CSI}1m${CSI}36m    Building${CSI}0m [===>   ] ${i}/40: crate-${i}\r${CSI}K`,
    ].join(""),
  ),
);
record(
  "npm",
  [
    "npm warn deprecated inflight@1.0.6: This module is not supported\n",
    ...times(30, (i) => `${pick(["⠋", "⠙", "⠹", "⠸"])} idealTree: timing ${i}\r`),
    `${CSI}2K${CSI}1G\nadded 412 packages in 9s\n\n${CSI}32m✓${CSI}39m 61 tests passed\n`,
  ],
  DEFAULT_MAX,
  { steps: true },
);
record(
  "docker layers",
  ["a: waiting\nb: waiting\nc: waiting\n"].concat(
    times(30, (i) => `${CSI}3A${CSI}2Ka: ${i}%\n${CSI}2Kb: ${i * 2}%\n${CSI}2Kc: ${i * 3}%\n`),
  ),
  DEFAULT_MAX,
  { steps: true },
);
record(
  "saved cursor",
  [`head\n${E}7${CSI}31mone\ntwo\n`, `${E}8X`, `${CSI}s\n\nmore${CSI}u!`, `${CSI}5B${CSI}s${CSI}5A`, "tail"],
  DEFAULT_MAX,
  { steps: true },
);
record("cjk redraw", ["进度: 10%\r进度: 100%\n完成\n", `${CSI}A${CSI}3CX`, "\rab\u0301${CSI}4GY"], DEFAULT_MAX, { steps: true });
record("emoji", ["👍🏽 ok 🇺🇸🇺🇸 👨\u200d👩\u200d👧\r\n☝🏽 x", "\r${CSI}1CZ\n"], DEFAULT_MAX, { steps: true });
for (const max of [5, 6, 7, 8, 9, 10, 11]) {
  record(`emoji tail ${max}`, ["ab👍🏽cd🇺🇸🇬🇧ef☝\ufe0f🏽g\u0301hij"], max);
}

// Every split position.
splits("sgr colors", `a ${CSI}1;38;2;10;200;30mgreen ${CSI}38:5:200mpink${CSI}0m end\n`);
splits("crlf", "one\r\ntwo\r\n\r\nthree\rT\n");
splits("redraw", `layer a: 10%\nlayer b: 10%\n${CSI}2A${CSI}2Klayer a: 60%\n${CSI}2Klayer b: 40%\n`);
splits("osc and st", `a${E}]0;title\u0007b${E}]8;;u${E}\\c${E}P1$r${E}\\d${E}(Be${E}#8f\u009b31mg\u009d0;t\u009ch`);
splits("long osc", `a${E}]0;${"t".repeat(100)}\u0007b${E}]0;${"t".repeat(80)}${E}\\c`);
splits("controls in csi", `a${CSI}3\r\n1mb${CSI}\0 2;3Hc${E}\r\b[4md${E}[1;${E}[32me`);
splits("delete and insert", `FAILED: upload\r${CSI}8P${CSI}P${CSI}P${CSI}3@ab${CSI}2X\n`);
splits("wide edits", `进度完成\r${CSI}1C${CSI}2P|${CSI}3G${CSI}@x${CSI}4G${CSI}K\n进度\r${CSI}1CX${CSI}2G${CSI}1K`, DEFAULT_MAX, ["|"]);
splits("small budget", "abcdef\rX\u001b[31mred\u001b[0m\nnext line\r\u001b[2Kdone\n", 17, ["|"]);
splits("tiny budget", "abcdef\rX\u001b[31mred\u001b[0m\nnext line\r\u001b[2Kdone\n", 3, ["|"]);
splits("tab trims", "0123456进\u0301 9abcdef\rA\u0301\tB\u0301\tC\u0301\tD", 17, ["|"]);
splits("tabs", "name\tsize\t\n\tindented 进\tx\nlint:   FAIL\r\tPASS\ttail\t", 1024, ["|"]);

// Limits.
const lines = times(2000, (i) => `line ${i}`).join("\n");
record("tail of lines", [lines], 1000);
record("tail newline far", ["abcdefgh\nij\nklmnop"], 8);
record("tail newline near", ["abcdefgh\nijk\nlmnop"], 8);
record("colored tail", times(200, (i) => `${CSI}3${i % 8}mrow ${i} ${"y".repeat(i % 13)}`), 300);
record("long colored line", times(60, (i) => `${sgr()}part ${i} `), 100);
record("flood of lines", times(40, () => "y\n".repeat(200)), 4096);
record("endless line", ["y\n".repeat(50)].concat(times(60, () => ".".repeat(100))), 4096);
record("flood of blank lines", ["\n".repeat(70000), "end"]);
record("default budget", times(30, (i) => times(100, (j) => `${i}.${j} ${"z".repeat((i + j) % 60)}\n`).join("")));
record("default budget colored", times(30, (i) => times(60, (j) => `${CSI}3${j % 8}m${i}.${j}${CSI}0m ${"w".repeat((i + j) % 40)}\n`).join("")));
record("one long line", [`${"q".repeat(70000)}\rhead`, "tail"]);
record("run limit", times(2400, (i) => `${CSI}3${1 + (i % 6)}m${i % 10}`).concat(["\rredraw"]));
record("run limit alternating", times(1300, (i) => `${CSI}3${1 + (i % 6)}ma${CSI}0mb`));
record("run limit redraw", [times(2100, (i) => `${CSI}3${1 + (i % 6)}mc`).join("") + "\r" + times(100, () => `${CSI}35mZ`).join("")]);
record("huge column", [`a${CSI}999999999Cb\n${CSI}999999999Gc\td\te`], 200);
record("huge counts", [`abc\r${CSI}999999999@x\n${CSI}999999999bq${CSI}999999999X${CSI}999999999P${CSI}999999999M${CSI}999999999L${CSI}999999999S${CSI}999999999T${CSI}99999999999999999999A.`], 64);
record("marks flood", [`a${"\u0301".repeat(8200)}${CSI}999999999b`, "b"]);
record("window over budget below cursor", [`${"m".repeat(50)}\n${"n".repeat(50)}\n${"o".repeat(50)}${CSI}2A\rX`], 80, { steps: true });
record("trimmed saved", [times(40, (i) => `line ${i}`).join("\n"), `${CSI}1A\rLINE`], 120, { steps: true });

// Where unicode-width measures differently from the TypeScript; the test lists these.
record("width spacing mark", ["\u0915\u0940|\u001b[4GX"]);
record("width hangul jamo", ["\u1112\u1161\u11ab|\u001b[4GX"]);
record("width khmer beyyal", ["\u17d8|\u001b[5GX"]);

// Spans and styles.
const styled = [
  times(30, (i) => `${sgr()}w${i}${i % 4 === 0 ? "\n" : ""}`).join(""),
  ...times(30, () => times(12, () => `${sgr()}${pick(WORDS)}`).join("")),
  `${CSI}30;42m PASS ${CSI}0m${CSI}7m inverse ${CSI}0;7;31;44m both ${CSI}0;2;3;4;9mall`,
];
const hex = (value) => {
  if (value === undefined) return null;
  if (value.startsWith("#")) return value;
  return `#${value.match(/\d+/g).map((n) => Number(n).toString(16).padStart(2, "0")).join("")}`;
};
for (const [i, input] of styled.entries()) {
  const text = ts.normalizeTerminalOutput(input).text;
  const maxSpans = i % 5 === 0 ? 7 : undefined;
  for (const theme of ["dark", "light"]) {
    records.push({
      kind: "spans",
      name: `spans ${i} ${theme}`,
      text,
      theme,
      maxSpans: maxSpans ?? null,
      spans: ts
        .terminalOutputSpans(text, ts.TERMINAL_PALETTES[theme], maxSpans)
        .map(({ text, style }) => [
          text,
          hex(style?.color),
          hex(style?.backgroundColor),
          [
            style?.fontWeight && "bold",
            style?.opacity && "dim",
            style?.fontStyle && "italic",
            style?.textDecorationLine,
          ]
            .filter(Boolean)
            .join(" "),
        ]),
    });
  }
}
for (let i = 0; i < 200; i += 1) {
  const input = times(1 + random(12), token).join("");
  records.push({ kind: "plain", name: `plain text ${i}`, input, text: ts.terminalOutputPlainText(input) });
}

mkdirSync(dirname(out), { recursive: true });
const body = records.map((entry) => JSON.stringify(entry)).join("\n");
const packed = gzipSync(body, { level: 9 });
writeFileSync(out, packed);
console.log(`${records.length} records, ${packed.length} bytes to ${out}`);
