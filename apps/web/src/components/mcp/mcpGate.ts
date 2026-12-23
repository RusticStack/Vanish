/** What stands between the user and the wizard's steps. Only `open` lets them go on. */
export type McpGate =
  | { readonly kind: "checking" }
  | { readonly kind: "disconnected" }
  | { readonly kind: "update" }
  | { readonly kind: "no-address" }
  | { readonly kind: "open"; readonly mcpUrl: string };

export function resolveMcpGate(input: {
  readonly connected: boolean;
  /** The environment's `mcpApprovalCodes` capability; undefined until its config loads. */
  readonly approvalCodes: boolean | undefined;
  /** Null when the environment has no address an agent can sign in at. */
  readonly mcpUrl: string | null;
}): McpGate {
  if (!input.connected) return { kind: "disconnected" };
  if (input.approvalCodes === undefined) return { kind: "checking" };
  if (!input.approvalCodes) return { kind: "update" };
  if (input.mcpUrl === null) return { kind: "no-address" };
  return { kind: "open", mcpUrl: input.mcpUrl };
}
