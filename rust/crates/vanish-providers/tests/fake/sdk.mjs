// Stands in for the Agent SDK in checks. The file FAKE_CLAUDE names says what the program would
// answer; FAKE_LOG collects the options it was started with. No program is started.
import { appendFileSync, existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

const json = (path) => (existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : {});

function answer(value) {
  if (value === "never") return new Promise(() => {});
  if (value?.error) return Promise.reject(new Error(value.error));
  return Promise.resolve(value);
}

export function query({ options }) {
  const { env } = options;
  const scenario = json(env.FAKE_CLAUDE);
  const given = typeof options.settings === "string" ? json(options.settings) : options.settings;
  if (env.FAKE_LOG) appendFileSync(env.FAKE_LOG, `${JSON.stringify({ query: { ...options, env, settings: given } })}\n`);
  let close;
  const closed = new Promise((resolve) => (close = resolve));
  options.abortController?.signal.addEventListener("abort", close);
  return {
    async *[Symbol.asyncIterator]() {
      await closed;
    },
    close,
    initializationResult: () => answer((options.cwd && scenario.folders?.[options.cwd.split(/[\\/]/).pop()]) ?? scenario.init ?? {}),
    usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET: () => answer(scenario.usage ?? {}),
    // Only the TypeScript asks this. It is not part of the SDK's documented interface.
    getSettings: async () => {
      const user = json(join(env.CLAUDE_CONFIG_DIR ?? join(env.HOME, ".claude"), "settings.json"));
      return {
        effective: { ...user, env: { ...user.env, ...given?.env } },
        sources: [{ source: "user", settings: user }, { source: "flag", settings: given }],
      };
    },
  };
}
