import { expect, it, vi } from "vite-plus/test";

import { readMediaBlob } from "./mediaContent";

it("reports a failed fetch with its HTTP status", async () => {
  using _fetch = vi
    .spyOn(globalThis, "fetch")
    .mockResolvedValue(new Response(null, { status: 404 }));

  await expect(readMediaBlob("https://example.com/image.png")).rejects.toThrow(
    "Could not fetch the file (HTTP 404).",
  );
});
