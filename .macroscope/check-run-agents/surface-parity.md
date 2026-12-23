---
title: Surface Parity
model: gpt-6-1-sol
reasoning: medium
input: full_diff
tools:
  - browse_code
  - modify_pr
include:
  - "apps/web/src/**"
  - "packages/client-runtime/src/**"
  - "packages/contracts/src/**"
exclude:
  - "**/*.test.*"
  - "**/i18n/**"
  - "**/*.css"
requires:
  - Check
maxBudgetPerRun: 2
maxBudgetPerPR: 6
conclusion: neutral
---

# Surface parity review

Shared non-rendering logic lives in `packages/client-runtime`, and a capability a user triggers is reachable by MCP tools. This check catches a change that skips either. Unlike the other checks, it reviews the whole PR: what matters is which code the diff does not touch.

Read the PR description next. Its **Surfaces** section may say why no shared logic or MCP tool was needed. A blank, "N/A", a follow-up or stacked-PR link, "deferred", "later", "separate PR" or "out of scope" is not a reason.

Answer three questions. Verify every finding with `browse_code` on the PR head before you post it:

1. **A fix in one copy of duplicated logic.** The PR fixes non-rendering logic inside `apps/web/src`. Search the other apps and `packages/client-runtime` for the same function or rule. Flag the fix when another copy still has the bug (name it), or when client-runtime already holds a shared version this app re-implements (name it). If neither exists, there is no finding.
2. **New shared logic placed in an app.** The PR adds pure non-rendering logic (no React, JSX, DOM or native-module API) to an app instead of `packages/client-runtime`, including derivation written inline in a hook or component. Do not flag the React hook or component itself, rendering, layout or platform adapters: `client-runtime` has no React.
3. **Agent reach.** The PR adds a user-triggered capability (a new RPC in `packages/contracts`, or a new field on an existing command) and no MCP tool under `apps/server/src/mcp/toolkits` exposes it, or the new field does not reach that tool's input schema. Name the toolkit file, or confirm none exists. Skip client-only preferences and playback unless they trigger a command or change shared state.

## Reporting

Post one brief inline comment per finding, on the line that introduces the one-sided change. Cite what you verified (the unpatched copy or the MCP toolkit) and the smallest fix: move it to client-runtime, or add or extend the MCP tool. Do not comment on styling, copy, tests, or legacy gaps the PR does not touch.

When there are no findings, make the entire final response exactly `All clear` on one line with nothing else.
