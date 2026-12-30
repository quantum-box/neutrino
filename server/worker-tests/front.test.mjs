// What the Worker does in front of the server. Run with `node --test` after `worker-build --release`.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { request } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const limit = (name) => readFileSync(join(import.meta.dirname, "../wrangler.toml"), "utf8")
  .match(new RegExp(`name = "${name}"[^[]*limit = (\\d+)`))[1];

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

test("one address cannot ask without end", async (t) => {
  const most = Number(limit("STRANGERS"));
  const ask = await start(t, 8795, { STRANGERS: most });
  // The minutes are counted by the clock: not over the end of one.
  const left = 60_000 - (Date.now() % 60_000);
  if (left < 10_000) await new Promise((r) => setTimeout(r, left));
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
