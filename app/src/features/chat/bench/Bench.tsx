// Measures a long chat: opened by bench.test.tsx, never part of the app.
import { signal, Storage, Text, View, type ListRef } from "nsh";
import { ChatFeed } from "vanish-native";
import { chatOf } from "../samples/build";
import { longChat } from "../samples/long";
import { folds, place, Spike } from "./spike";

const sleep = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));
const frame = () => new Promise<number>((done) => requestAnimationFrame(done));
const short = () => Math.round(place.content - place.offset - place.height);

const summary = (samples: number[]) => {
  const sorted = [...samples].sort((a, b) => a - b);
  const at = (share: number) => (sorted[Math.min(sorted.length - 1, Math.floor(share * sorted.length))] ?? 0).toFixed(1);
  return `n ${sorted.length} p50 ${at(0.5)} p95 ${at(0.95)} worst ${at(1)}`;
};

async function frames(ms: number, step?: (at: number) => void) {
  const gaps: number[] = [];
  let last = await frame();
  const start = last;
  while (last - start < ms) {
    step?.(last - start);
    const now = await frame();
    gaps.push(now - last);
    last = now;
  }
  return summary(gaps);
}

export default function Bench() {
  const feed = signal<ChatFeed | null>(null);
  const done = signal(false);
  const lines: string[] = [];
  const say = (line: string) => {
    lines.push(line);
    console.log("BENCH " + line);
  };
  let list: ListRef | null = null;

  const run = async () => {
    const turns = Number((await Storage.getItem("turns")) ?? "1250");
    const chat = longChat(turns);
    chat.push({ user: "Go on.", status: "running", steps: [{ say: "Working on it.", streaming: true }] });
    let at = performance.now();
    const json = chatOf(chat);
    say(`sample made in ${(performance.now() - at).toFixed(0)} ms, ${(json.length / 1e6).toFixed(1)} MB`);
    at = performance.now();
    const source = ChatFeed.sample(json);
    say(`read in Rust in ${(performance.now() - at).toFixed(0)} ms, ${source.keys().length} rows`);
    at = performance.now();
    feed.set(source);
    await frame();
    const first = performance.now() - at;
    await frame();
    say(`first frame ${first.toFixed(1)} ms, second ${(performance.now() - at).toFixed(1)} ms, short of the end ${short()}`);
    await sleep(800);
    say(`settled: short of the end ${short()}, content ${Math.round(place.content)}`);
    say(`idle frames ${await frames(1000)}`);

    // Scrolls up a screen a second faster each time.
    for (const speed of [1200, 4000, 12000]) {
      const from = place.offset;
      say(`scroll ${speed} pt/s ${await frames(1500, (t) => list?.scrollToOffset({ offset: Math.max(0, from - (t / 1000) * speed), animated: false }))}`);
    }
    at = performance.now();
    list?.scrollToIndex({ index: 100, animated: false });
    await frame();
    say(`jump to row 100 ${(performance.now() - at).toFixed(1)} ms`);
    await sleep(300);

    list?.scrollToEnd({ animated: false });
    await sleep(400);
    const fold = `run-${chat.length - 1}`;
    const top = async () => Math.round((await folds.get(fold)?.measure())?.pagePosition.y ?? -1);
    for (const what of ["open", "close"]) {
      const was = await top();
      at = performance.now();
      source.toggle(fold);
      await frame();
      await frame();
      say(`${what} the last fold at the end: header ${was} -> ${await top()}, ${(performance.now() - at).toFixed(1)} ms, short ${short()}`);
      await sleep(300);
      say(`  later: header ${await top()}, short ${short()}`);
    }

    const id = `item-${chat.length}-0`;
    const text = "And **then** the next part of the answer comes with `code` in it, a little at a time. ";
    const words = text.split(/(?<= )/);
    let word = 0;
    const stream = (perSecond: number) => {
      let sent = 0;
      return (t: number) => {
        const due = Math.floor((t / 1000) * perSecond);
        let piece = "";
        for (; sent < due; sent++) piece += words[word++ % words.length] + (word % 160 === 0 ? "\n\n" : "");
        if (piece) source.append(id, piece);
      };
    };
    const before = place.offset;
    say(`stream while reading elsewhere ${await frames(2000, stream(60))}, moved ${Math.round(place.offset - before)}`);
    list?.scrollToEnd({ animated: false });
    await sleep(500);
    say(`back at the end: short ${short()}`);
    say(`stream 60 words/s ${await frames(3000, stream(60))}, short ${short()}`);
    say(`stream 200 words/s ${await frames(3000, stream(200))}, short ${short()}`);
    await sleep(300);
    say(`after the stream: short ${short()}`);
    done.set(true);
  };

  void run().catch((error) => {
    say(`FAILED ${String(error)}`);
    done.set(true);
  });

  return (
    <View class="flex-1 bg-background">
      {feed() ? <Spike feed={feed()!} onList={(ref) => (list = ref)} /> : null}
      {done() ? <Text testID="result">{lines.join("\n")}</Text> : null}
    </View>
  );
}
