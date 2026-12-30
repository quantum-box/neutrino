// What the Worker does in front of the server. Run with `node --test` after `worker-build --release`.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, rmSync } from "node:fs";
import { request } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

async function start(t, port, env) {
  const dir = mkdtempSync(join(tmpdir(), "front-"));
  const server = spawn(join(import.meta.dirname, "chat-server.mjs"), {
    env: { ...process.env, BIND: `127.0.0.1:${port}`, DATABASE_PATH: join(dir, "server.db"), ...env },
    stdio: ["ignore", "ignore", "inherit"],
  });
  t.after(async () => {
    server.kill();
    await once(server, "exit");
    rmSync(dir, { recursive: true });
  });
  const ask = (method, path, headers = {}) => new Promise((done, fail) => {
    const r = request({ host: "127.0.0.1", port, method, path, headers: { "content-type": "application/json", ...headers } }, (answer) => {
      answer.resume();
      answer.on("end", () => done(answer.statusCode));
    });
    r.on("error", fail);
    r.end(method === "POST" ? "{}" : undefined);
  });
  for (let i = 0; i < 100; i++) {
    if (await ask("GET", "/health").catch(() => 0)) return ask;
    await new Promise((r) => setTimeout(r, 100));
  }
  assert.fail("the server did not start");
}

// The minutes are counted by the clock: not over the end of one.
async function withinAMinute() {
  const left = 60_000 - (Date.now() % 60_000);
  if (left < 10_000) await new Promise((r) => setTimeout(r, left));
}

test("one address cannot ask without end", async (t) => {
  const most = 60; // the usual one, which an empty setting gives
  const ask = await start(t, 8795, { STRANGERS: "" });
  await withinAMinute();
  const answers = [];
  for (let i = 0; i < most + 5; i++) answers.push(await ask("POST", "/v1/signin"));
  assert.ok(answers.slice(0, most).every((a) => a !== 429), String(answers));
  assert.ok(answers.slice(most).every((a) => a === 429), String(answers));
  assert.equal(await ask("GET", "/health"), 200, "who is signed in goes on");
});

test("codes in the log are for this computer only", async (t) => {
  const ask = await start(t, 8796, { SMS: "log" });
  assert.equal(await ask("GET", "/health"), 200);
  assert.equal(await ask("GET", "/health", { host: "chat.example.com" }), 503);
});

test("behind Tachyon Cloud Apps, everyone is counted alone, and nobody can pretend", async (t) => {
  const ask = await start(t, 8797, { STRANGERS: "2", TXCLOUD_ORIGIN_TOKEN: "right" });
  await withinAMinute();
  const from = (ip, token) => ask("POST", "/v1/signin", { "x-txcloud-client-ip": ip, "x-txcloud-origin-token": token });
  for (const ip of ["192.0.2.1", "192.0.2.2"]) {
    assert.notEqual(await from(ip, "right"), 429);
    assert.notEqual(await from(ip, "right"), 429);
    assert.equal(await from(ip, "right"), 429);
  }
  // Without the secret the header is worth nothing: all of these are one address.
  const answers = [];
  for (let i = 0; i < 3; i++) answers.push(await from(`198.51.100.${i}`, "wrong"));
  assert.deepEqual(answers.map((a) => a === 429), [false, false, true]);
});
