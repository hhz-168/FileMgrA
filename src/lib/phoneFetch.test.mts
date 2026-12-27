import assert from "node:assert/strict";
import test from "node:test";
import { phoneFetchJson } from "./phoneFetch.ts";

test("phone fetch returns json", async () => {
  const fetchImpl = async () =>
    new Response(JSON.stringify({ ok: true }), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  assert.deepEqual(
    await phoneFetchJson("/s/token/api", "/list?path=", 1000, fetchImpl as typeof fetch),
    { ok: true }
  );
});

test("phone fetch times out instead of loading forever", async () => {
  const fetchImpl = (_url: string, init?: RequestInit) =>
    new Promise<Response>((_resolve, reject) => {
      init?.signal?.addEventListener("abort", () =>
        reject(new DOMException("aborted", "AbortError"))
      );
    });
  await assert.rejects(
    phoneFetchJson("/s/token/api", "/list?path=", 10, fetchImpl as typeof fetch),
    (err: { code?: string }) => err.code === "PHONE_SHARE_TIMEOUT"
  );
});

test("phone fetch surfaces http error code", async () => {
  const fetchImpl = async () =>
    new Response(JSON.stringify({ code: "NOT_FOUND", message: "not found" }), {
      status: 404,
      headers: { "Content-Type": "application/json" },
    });
  await assert.rejects(
    phoneFetchJson("/s/token/api", "/list?path=", 1000, fetchImpl as typeof fetch),
    (err: { code?: string }) => err.code === "NOT_FOUND"
  );
});
