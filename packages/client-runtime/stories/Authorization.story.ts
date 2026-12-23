import { describe, expect, it } from "@effect/vitest";
import * as Effect from "effect/Effect";

import type { InMemoryStorage } from "../testkit/FakePlatform.ts";
import type { StoryStep } from "../testkit/story/Runner.ts";
import * as Story from "../testkit/story/Story.ts";

const { Auth } = Story;

describe("Spec: Authorization and DPoP Renewal", () => {
  it.effect("enforces address-class authorization timeouts (3s LAN vs 10s tailnet and SSH)", () => {
    const lan = Story.Host.define("env-auth-lan", {
      label: "LAN Auth Box",
      httpBaseUrl: "http://192.168.1.90:3773",
    });
    const tailnet = Story.Host.define("env-auth-tail", {
      label: "Tailnet Auth Box",
      httpBaseUrl: "http://100.101.102.90:3773",
    });
    const sshLoopback = Story.Host.define("env-ssh-loopback", {
      label: "SSH Loopback",
      httpBaseUrl: "http://127.0.0.1:4010",
    });

    return Story.make({
      name: "address-class-auth-timeouts",
      hosts: [lan, tailnet, sshLoopback],
    })(
      Story.Host.setHttpSilent(lan, true),
      Story.Host.setHttpSilent(tailnet, true),
      Story.Host.setHttpSilent(sshLoopback, true),
      Auth.startAttempt(lan, { as: "lan", kind: "bearer", connectionMethod: "direct" }),
      Auth.startAttempt(tailnet, { as: "tailnet", kind: "bearer", connectionMethod: "direct" }),
      Auth.startAttempt(sshLoopback, { as: "ssh", kind: "bearer", connectionMethod: "ssh" }),
      Story.advance("3100 millis"),
      Auth.expectAttempt("lan", {
        failed: { tag: "ConnectionTransientError", reason: "timeout" },
      }),
      Auth.expectAttempt("tailnet", "pending"),
      Auth.expectAttempt("ssh", "pending"),
      Story.advance("7500 millis"),
      Auth.expectAttempt("tailnet", { failed: {} }),
      Auth.expectAttempt("ssh", { failed: {} }),
    );
  });

  it.effect(
    "enforces checked-descriptor cache rules and blocks warm identity impersonation without fetching ws-ticket",
    () => {
      const lan = Story.Host.define("env-auth-lan", {
        label: "LAN Auth Box",
        httpBaseUrl: "http://192.168.1.90:3773",
      });

      return Story.make({ name: "checked-descriptor-cache-and-pinning", hosts: [lan] })(
        // Single-use cache hit (0 fetches), then next authorize re-reads (+1).
        Auth.rememberCounts(lan),
        Auth.rememberCheckedDescriptor(lan, { keepHost: true }),
        Auth.authorize(lan, { mode: "bearer" }),
        Auth.expectCounts(lan, { descriptorFetchesDelta: 0 }),
        Auth.authorize(lan, { mode: "bearer" }),
        Auth.expectCounts(lan, { descriptorFetchesDelta: 1 }),

        // 6s TTL expiry drops cache (+1).
        Auth.rememberCheckedDescriptor(lan, { keepHost: true }),
        Story.advance("6100 millis"),
        Auth.authorize(lan, { mode: "bearer" }),
        Auth.expectCounts(lan, { descriptorFetchesDelta: 2 }),

        // Plain LAN with keepHost=false refuses cached descriptor and re-reads (+1).
        Auth.rememberCheckedDescriptor(lan, { keepHost: false }),
        Auth.authorize(lan, { mode: "bearer" }),
        Auth.expectCounts(lan, { descriptorFetchesDelta: 3 }),

        // Cached mismatch or Option.none() forces a fresh read instead of poisoning/blocking (+2).
        Auth.rememberCheckedDescriptor(lan, { keepHost: true, environmentId: "stale-cached-id" }),
        Auth.authorize(lan, { mode: "bearer" }),
        Auth.expectCounts(lan, { descriptorFetchesDelta: 4 }),
        Auth.rememberCheckedDescriptor(lan, { keepHost: true, none: true }),
        Auth.authorize(lan, { mode: "bearer" }),
        Auth.expectCounts(lan, { descriptorFetchesDelta: 5 }),

        // Warm identity change blocks with configuration without requesting ws-ticket.
        Auth.setIdentity(lan, "impostor-env"),
        Auth.rememberCounts(lan),
        Auth.authorize(lan, {
          mode: "bearer",
          expectFailure: { tag: "ConnectionBlockedError", reason: "configuration" },
        }),
        Auth.expectCounts(lan, { wsTicketFetchesDelta: 0 }),
        Auth.setIdentity(lan, null),
      );
    },
  );

  it.effect(
    "renews expired direct DPoP tokens, preserves structured 401 failureCause/traceId, and retries session_expired once",
    () => {
      const lan = Story.Host.define("env-auth-lan", {
        label: "LAN Auth Box",
        httpBaseUrl: "http://192.168.1.90:3773",
        dpopEnabled: true,
      });

      return Story.make({ name: "direct-dpop-renewal-and-401s", hosts: [lan] })(
        Auth.seedDirectDpop(lan, { accessToken: "expired-direct-token", expiresInMs: -1_000 }),
        Auth.authorize(lan, {
          mode: "direct-dpop",
          expectHttpAuthTag: "Dpop",
          expectRenewedFrom: "expired-direct-token",
        }),
        Auth.rememberCounts(lan),

        Auth.setHostFault(lan, {
          wsTicket: {
            status: 401,
            dpopFailureReason: "key_mismatch",
            traceId: "trace-dpop_proof_rejected",
            once: true,
          },
        }),
        Auth.authorize(lan, {
          mode: "direct-dpop",
          expectFailure: {
            tag: "ConnectionBlockedError",
            failureCause: "dpop_proof_rejected",
            traceId: "trace-dpop_proof_rejected",
          },
        }),

        Auth.setHostFault(lan, {
          wsTicket: {
            status: 401,
            credentialFailureReason: "session_revoked",
            traceId: "trace-session_revoked",
            once: true,
          },
        }),
        Auth.authorize(lan, {
          mode: "direct-dpop",
          expectFailure: {
            tag: "ConnectionBlockedError",
            failureCause: "session_revoked",
            traceId: "trace-session_revoked",
          },
        }),
        Auth.expectCounts(lan, { tokenExchangesDelta: 0 }),

        Auth.setHostFault(lan, {
          wsTicket: { status: 401, credentialFailureReason: "session_expired", once: true },
        }),
        Auth.authorize(lan, { mode: "direct-dpop" }),
        Auth.expectCounts(lan, { tokenExchangesDelta: 1 }),
      );
    },
  );

  it.effect(
    "preserves live WS across HTTP DPoP refresh and coalesces 6-way renewal despite initiator interruption",
    () => {
      const box = Story.Host.define("env-dpop-refresh", {
        label: "DPoP Box",
        httpBaseUrl: "https://dpop-box.example.test",
        dpopEnabled: true,
      });

      return Story.make({ name: "dpop-refresh-and-coalescing", hosts: [box] })(
        Story.Client.registerDpop(box),
        Story.Client.awaitConnected(box, { minGeneration: 1 }),

        // Live WS stays healthy (gen 1, 0 new sockets) when HTTP DPoP token expires and refreshes.
        Auth.setStoredDpop(box, { accessToken: "expired-http-token", expiresInMs: -1_000 }),
        Auth.rememberCounts(box),
        Auth.fetchSessionState(box, { expectAuthenticated: true }),
        Auth.expectCounts(box, { tokenExchangesDelta: 1, socketsDelta: 0 }),
        Story.Client.expectConnected(box, { generation: 1 }),

        // 6-way renewal survives initiator interruption and guards stale rejectedAccessToken.
        Auth.setStoredDpop(box, { accessToken: "expired-for-coalesce", expiresInMs: -1_000 }),
        Story.HttpAuth.setTokenExchange(box, { stall: true }),
        Auth.rememberCounts(box),
        Auth.startAttempt(box, { as: "coalesce", kind: "dpop-http", count: 6 }),
        Story.HttpAuth.awaitRequest(box, "token"),
        Auth.interruptFirst("coalesce"),
        Story.HttpAuth.setTokenExchange(box, null),
        Auth.expectAttempt("coalesce", { sharedToken: { count: 5, saveAs: "coalesced" } }),
        // The interrupted initiator's request, then one renewal for everyone else.
        Auth.expectCounts(box, { tokenExchangesDelta: 2 }),

        Auth.rememberCounts(box),
        Auth.authorize(box, {
          mode: "dpop-http",
          rejectedAccessToken: "expired-for-coalesce",
          expectSameTokenAs: "coalesced",
        }),
        Auth.expectCounts(box, { tokenExchangesDelta: 0 }),
      );
    },
  );

  const lanEndpoint = {
    httpBaseUrl: "http://192.168.1.77:3773",
    wsBaseUrl: "ws://192.168.1.77:3773",
  };
  const lanBox = Story.Host.define("env-dpop-lan", {
    label: "LAN DPoP Box",
    // Paired over plain HTTP, so its token may also go to a plain LAN address.
    httpBaseUrl: "http://deep-direct.example.test",
    aliasOrigins: [lanEndpoint.httpBaseUrl],
    dpopEnabled: true,
  });
  const lanConnectionId = `bearer:${lanBox.environmentId}:${lanBox.options.httpBaseUrl}`;
  const savedLanToken = (storage: InMemoryStorage) => {
    const saved = storage.credentials.get(lanConnectionId);
    return saved?._tag === "DpopConnectionCredential" ? saved.accessToken : undefined;
  };
  const expectLanMint = (...steps: Array<StoryStep>) => {
    let previousToken: string | undefined;
    let requestStart: number;
    let proofStart: number;
    return [
      Story.do("mark the start of the LAN mint", (state) => {
        previousToken = savedLanToken(state.storage);
        requestStart = state.host(lanBox).httpRequests.length;
        proofStart = state.dpopSigner.proofs.length;
      }),
      ...steps,
      Story.do("verify the LAN mint and saved token", (state) => {
        const url = `${lanEndpoint.httpBaseUrl}/oauth/token`;
        const requests = state.host(lanBox).httpRequests.slice(requestStart);
        const proofs = state.dpopSigner.proofs
          .slice(proofStart)
          .filter((p) => p.url.endsWith("/oauth/token"));
        expect(proofs).toMatchObject([{ method: "POST", url }]);
        const exchange = requests.find((r) => r.pathname === "/oauth/token");
        expect(exchange).toMatchObject({
          method: "POST",
          url,
          headers: { dpop: proofs[0]!.proof },
        });
        expect(new URLSearchParams(exchange!.body ?? "").get("subject_token")).toBe(previousToken);
        expect(savedLanToken(state.storage)).not.toBe(previousToken);
      }),
    ];
  };

  it.effect(
    "reuses the saved DPoP token over a second address and refuses token leak on impersonated LAN origin",
    () =>
      Story.make({ name: "lan-dpop-reuse-and-pinning", hosts: [lanBox] })(
        Story.Client.registerDpop(lanBox),
        Story.Client.awaitConnected(lanBox, { minGeneration: 1 }),

        Auth.rememberCounts(lanBox),
        Auth.authorize(lanBox, { mode: "direct-dpop", endpoint: lanEndpoint }),
        Auth.expectCounts(lanBox, { tokenExchangesDelta: 0, descriptorFetchesDelta: 1 }),

        Auth.saveStoredToken(lanBox, "before-impostor"),
        Auth.setIdentity(lanBox, "someone-else", { origin: lanEndpoint.httpBaseUrl }),
        Auth.rememberCounts(lanBox, { origin: lanEndpoint.httpBaseUrl }),
        Auth.authorize(lanBox, {
          mode: "direct-dpop",
          endpoint: lanEndpoint,
          expectFailure: { tag: "ConnectionBlockedError", reason: "configuration" },
        }),
        Auth.expectCounts(lanBox, { wsTicketFetchesDelta: 0, origin: lanEndpoint.httpBaseUrl }),
        Auth.expectDpopCache(lanBox, { sameAs: "before-impostor" }),

        // An expired token is not sent to the impostor either.
        Auth.setStoredDpop(lanBox, { expiresInMs: -1_000 }),
        Auth.rememberCounts(lanBox),
        Story.do("expect no token proof for a mismatched host", (state) => {
          const proofStart = state.dpopSigner.proofs.length;
          return state
            .auth()
            .authorizeDirectDpop({
              connectionId: lanConnectionId,
              expectedEnvironmentId: lanBox.environmentId,
              ...lanEndpoint,
            })
            .pipe(
              Effect.flip,
              Effect.map(() => expect(state.dpopSigner.proofs.slice(proofStart)).toEqual([])),
            );
        }),
        Auth.expectCounts(lanBox, { tokenExchangesDelta: 0, hostHttpRequestsDelta: 1 }),
        Auth.expectDpopCache(lanBox, { sameAs: "before-impostor" }),
      ),
  );

  it.effect("renews a saved token at the LAN address it connects to", () =>
    Story.make({ name: "lan-mint", hosts: [lanBox] })(
      Story.Client.registerDpop(lanBox),
      Story.Client.awaitConnected(lanBox, { minGeneration: 1 }),
      Auth.setStoredDpop(lanBox, { expiresInMs: -1_000 }),
      Auth.rememberCounts(lanBox),
      ...expectLanMint(Auth.authorize(lanBox, { mode: "direct-dpop", endpoint: lanEndpoint })),
      Auth.expectCounts(lanBox, { descriptorFetchesDelta: 1, tokenExchangesDelta: 1 }),
      Auth.setHostFault(lanBox, {
        wsTicket: { status: 401, credentialFailureReason: "session_expired", once: true },
      }),
      ...expectLanMint(Auth.authorize(lanBox, { mode: "direct-dpop", endpoint: lanEndpoint })),
      Auth.expectCounts(lanBox, { tokenExchangesDelta: 2 }),
    ),
  );

  const connectLan = () => [
    Story.Client.registerDpop(lanBox),
    Story.Client.awaitConnected(lanBox, { minGeneration: 1 }),
    Auth.setStoredDpop(lanBox, { expiresInMs: 120_000 }),
    Story.Connection.pushDiscovery(lanBox, {
      directEndpoints: [{ httpBaseUrl: lanEndpoint.httpBaseUrl, kind: "lan" }],
    }),
    Story.Client.awaitConnected(lanBox, { minGeneration: 2 }),
    Story.Connection.expectState(lanBox, {
      prepared: { httpBaseUrlContains: lanEndpoint.httpBaseUrl },
    }),
    Auth.rememberCounts(lanBox),
  ];

  it.effect("renews a rejected HTTP token at the learned LAN address", () =>
    Story.make({ name: "learned-lan-http", hosts: [lanBox] })(
      ...connectLan(),
      Story.HttpAuth.respond(lanBox, "session", { kind: "unauthenticated-once-then-ok" }),
      ...expectLanMint(Story.HttpAuth.fetch(lanBox, "session", { auth: "current-prepared" })),
      Story.HttpAuth.expectSuccess(Story.HttpAuth.SESSION),
      Story.HttpAuth.expectLastCall({
        urls: [
          `${lanEndpoint.httpBaseUrl}/api/auth/session`,
          `${lanEndpoint.httpBaseUrl}/api/auth/session`,
        ],
        tokenExchanges: 1,
        freshDpopTokenOnRetry: true,
      }),
    ),
  );

  it.effect("renews a live socket at the learned LAN address before expiry", () =>
    Story.make({ name: "learned-lan-live-renewal", hosts: [lanBox] })(
      ...connectLan(),
      ...expectLanMint(Story.advance("60 seconds")),
      Auth.expectCounts(lanBox, { tokenExchangesDelta: 1, socketsDelta: 0 }),
    ),
  );

  it.effect(
    "preserves live WS on failed HTTP DPoP refresh and recovers after failed renewals",
    () => {
      const box = Story.Host.define("env-dpop-faults", {
        label: "Fault DPoP Box",
        httpBaseUrl: "https://deep-direct.example.test",
        dpopEnabled: true,
      });

      return Story.make({ name: "dpop-failure-isolation", hosts: [box] })(
        Story.Client.registerDpop(box),
        Story.Client.awaitConnected(box, { minGeneration: 1 }),

        // Failing HTTP DPoP refresh leaves live WS intact (gen 1, 0 new sockets).
        Auth.setStoredDpop(box, { expiresInMs: -1_000 }),
        Auth.rememberCounts(box),
        Auth.setHostFault(box, { tokenExchange: { networkError: true } }),
        Auth.fetchSessionState(box, { expectFailure: true }),
        Auth.expectCounts(box, { socketsDelta: 0 }),
        Story.Client.expectConnected(box, { generation: 1 }),

        // 6-way failed renewal fails every caller and holds no lock, so recovery succeeds.
        Auth.startAttempt(box, { as: "fail-batch", kind: "dpop-http", count: 6 }),
        Auth.expectAttempt("fail-batch", { failed: { tag: "ConnectionTransientError" } }),
        Auth.setHostFault(box, { tokenExchange: null }),
        Auth.authorize(box, { mode: "dpop-http", expectTruthyToken: true }),
      );
    },
  );

  it.effect("runs proactive DPoP renewal 60s before expiry and retries after 5s", () => {
    const box = Story.Host.define("env-dpop-proactive-timing", {
      label: "Proactive Timing Box",
      httpBaseUrl: "https://deep-direct.example.test",
      dpopEnabled: true,
    });

    return Story.make({ name: "proactive-dpop-renewal-timing", hosts: [box] })(
      Auth.seedDirectDpop(box, { accessToken: "expiring-token", expiresInMs: 120_000 }),
      Auth.rememberCounts(box),
      Auth.setHostFault(box, { tokenExchange: { networkError: true } }),
      Auth.startProactiveRenewal(box),
      Story.advance("59 seconds"),
      Auth.expectCounts(box, { tokenExchangesDelta: 0 }),
      Story.advance("1 second"),
      Auth.expectCounts(box, { tokenExchangesDelta: 1 }),
      Auth.setHostFault(box, { tokenExchange: null }),
      Story.advance("5 seconds"),
      Auth.expectCounts(box, { tokenExchangesDelta: 2 }),
      Auth.expectDpopCache(box, { directRenewedFrom: "expiring-token" }),
    );
  });

  it.effect(
    "runs proactive direct DPoP renewal and keeps retrying past expiry until host recovers",
    () => {
      const box = Story.Host.define("env-dpop-proactive-direct", {
        label: "Proactive Direct Box",
        httpBaseUrl: "https://deep-direct.example.test",
        dpopEnabled: true,
      });
      const directRenewId = `direct-renew:${box.environmentId}`;

      return Story.make({ name: "proactive-direct-dpop-renewal", hosts: [box] })(
        Auth.seedDirectDpop(box, {
          connectionId: directRenewId,
          accessToken: "direct-expiring-token",
          expiresInMs: 90_000,
        }),
        Auth.rememberCounts(box),
        Auth.setHostFault(box, { tokenExchange: { networkError: true } }),
        Auth.startProactiveRenewal(box, { connectionId: directRenewId }),
        Story.advance("30 seconds"),
        Auth.expectCounts(box, { tokenExchangesGreaterThan: 0 }),
        Auth.rememberCounts(box),
        Story.advance("70 seconds"),
        Auth.expectCounts(box, { tokenExchangesGreaterThan: 0 }),
        Auth.setHostFault(box, { tokenExchange: null }),
        Story.advance("60 seconds"),
        Auth.expectDpopCache(box, {
          connectionId: directRenewId,
          directRenewedFrom: "direct-expiring-token",
        }),
      );
    },
  );
});
