// The operators' pages through the Worker: at their own address only, and only with the company's sign-in.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer, request } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

async function start(t, port, env) {
  const dir = mkdtempSync(join(tmpdir(), "desk-"));
  const server = spawn(join(import.meta.dirname, "chat-server.mjs"), {
    env: { ...process.env, BIND: `127.0.0.1:${port}`, DATABASE_PATH: join(dir, "server.db"), TXCLOUD_ORIGIN_TOKEN: "right", DESK_URL: "https://desk.example", ...env },
    stdio: ["ignore", "ignore", "inherit"],
  });
  t.after(async () => {
    server.kill();
    await once(server, "exit");
    rmSync(dir, { recursive: true });
  });
  const ask = (path, headers = {}) => new Promise((done, fail) => {
    const r = request({ host: "127.0.0.1", port, path, headers }, (answer) => {
      let body = "";
      answer.on("data", (part) => (body += part));
      answer.on("end", () => done({ status: answer.statusCode, headers: answer.headers, body }));
    });
    r.on("error", fail);
    r.end();
  });
  for (let i = 0; i < 100; i++) {
    if (await ask("/health").catch(() => null)) return ask;
    await new Promise((r) => setTimeout(r, 100));
  }
  assert.fail("the server did not start");
}

const desk = { "x-forwarded-host": "desk.example", "x-txcloud-origin-token": "right" };

test("an operator signs in at the company, at the operators' address only", async (t) => {
  const asked = [];
  const tachyon = createServer(async (r, answer) => {
    let body = "";
    for await (const part of r) body += part;
    asked.push(r.url);
    const reply = (value) => answer.setHeader("content-type", "application/json").end(JSON.stringify(value));
    if (r.url === "/oauth2/token") return reply({ access_token: "access", refresh_token: "refresh" });
    if (r.url === "/oauth2/userinfo") return reply({ sub: r.headers.authorization === "Bearer access" ? "us_sato" : "" });
    answer.end();
  });
  tachyon.listen(0, "127.0.0.1");
  await once(tachyon, "listening");
  t.after(() => { tachyon.closeAllConnections(); tachyon.close(); });
  const ask = await start(t, 8799, {
    COMPANY_ISSUER: `http://127.0.0.1:${tachyon.address().port}`, COMPANY_CLIENT_ID: "client", COMPANY_CLIENT_SECRET: "secret", OPERATORS: "佐藤=us_sato",
  });

  // Neither the apps' address nor anyone who only claims to come in there.
  for (const headers of [{}, { "x-forwarded-host": "desk.example" }, { ...desk, "x-txcloud-origin-token": "wrong" }, { ...desk, "x-forwarded-host": "chat.example" }]) {
    assert.equal((await ask("/login", headers)).status, 404);
  }
  assert.equal((await ask("/v1/methods", desk)).status, 404, "and the apps' things are not there");

  const begun = await ask("/signin", desk);
  assert.equal(begun.status, 303);
  const [turn] = begun.headers["set-cookie"];
  assert.match(turn, /; Secure$/);
  const state = new URL(begun.headers.location).searchParams.get("state");
  const back = await ask(`/callback?code=code&state=${state}`, { ...desk, cookie: turn.split(";")[0] });
  assert.equal(back.status, 200);
  assert.deepEqual(asked, ["/oauth2/token", "/oauth2/userinfo", "/oauth2/revoke"]);
  const cookie = back.headers["set-cookie"][0].split(";")[0];
  const list = await ask("/", { ...desk, cookie });
  assert.equal(list.status, 200);
  assert.match(list.body, /佐藤/);
});

test("without the company's sign-in the pages are not there", async (t) => {
  const ask = await start(t, 8800, {});
  for (const path of ["/", "/login", "/health"]) assert.equal((await ask(path, desk)).status, 404, path);
});
