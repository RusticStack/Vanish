// Stands in for `gh api`: answers every request with `github.json` of the folder VANISH_FAKE.
import { appendFileSync, readFileSync } from "node:fs";

const folder = process.env.VANISH_FAKE;
appendFileSync(`${folder}/gh.jsonl`, `${JSON.stringify(process.argv.slice(2))}\n`);
process.stdout.write(`HTTP/2.0 200 OK\r\nContent-Type: application/json\r\n\r\n${readFileSync(`${folder}/github.json`, "utf8")}`);
