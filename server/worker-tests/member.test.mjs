// Signing in on Tachyon's pages, through the Worker: its requests go out by JavaScript there, and
// the keys are checked in WebAssembly. What else can go wrong is in tests/member.rs.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { once } from "node:events";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const sha = (text, form) => createHash("sha256").update(text).digest(form);
const port = 8798;
const base = `http://127.0.0.1:${port}`;

test("a member signs in, and the server keeps nothing open at Tachyon", async (t) => {
  const { privateKey, publicKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
  let challenge, issuer;
  const asked = [];
  const tachyon = createServer(async (request, answer) => {
    let body = "";
    for await (const part of request) body += part;
    const form = new URLSearchParams(body);
    const path = request.url.replace("/end-users/eud_1", "");
    asked.push(path);
    const reply = (value) => answer.setHeader("content-type", "application/json").end(JSON.stringify(value));
    if (path === "/oauth2/jwks") return reply({ keys: [{ ...publicKey.export({ format: "jwk" }), kid: "k1", alg: "RS256", use: "sig" }] });
    assert.equal(form.get("client_secret"), "secret");
    if (path === "/oauth2/revoke") {
      assert.equal(form.get("token"), "refresh");
      return answer.end();
    }
    assert.equal(path, "/oauth2/token");
    assert.equal(sha(form.get("code_verifier"), "base64url"), challenge);
    const part = (value) => Buffer.from(JSON.stringify(value)).toString("base64url");
    const claims = { iss: issuer, aud: "client", client_id: "client", sub: "eu_a", exp: Math.floor(Date.now() / 1000) + 600 };
    const text = `${part({ alg: "RS256", kid: "k1", typ: "at+jwt" })}.${part(claims)}`;
    reply({ access_token: `${text}.${sign("sha256", Buffer.from(text), privateKey).toString("base64url")}`, refresh_token: "refresh" });
  });
  tachyon.listen(0, "127.0.0.1");
  await once(tachyon, "listening");
  issuer = `http://127.0.0.1:${tachyon.address().port}/end-users/eud_1`;

  const dir = mkdtempSync(join(tmpdir(), "member-"));
  const server = spawn(join(import.meta.dirname, "chat-server.mjs"), {
    env: {
      ...process.env, BIND: `127.0.0.1:${port}`, DATABASE_PATH: join(dir, "server.db"), PUBLIC_URL: "https://chat.example",
      MEMBER_ISSUER: issuer, MEMBER_CLIENT_ID: "client", MEMBER_CLIENT_SECRET: "secret",
    },
    stdio: ["ignore", "ignore", "inherit"],
  });
  t.after(async () => {
    server.kill();
    await once(server, "exit");
    rmSync(dir, { recursive: true });
    tachyon.closeAllConnections();
    tachyon.close();
  });
  for (let i = 0; i < 100 && !(await fetch(`${base}/health`).catch(() => null)); i++) await new Promise((r) => setTimeout(r, 100));

  const post = async (path, body) => {
    const reply = await fetch(base + path, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
    return [reply.status, await reply.json()];
  };
  assert.equal((await (await fetch(`${base}/v1/methods`)).json()).tachyon, true);
  const verifier = "ab".repeat(32);
  const [begun, { url }] = await post("/v1/member/start", { challenge: sha(verifier, "hex") });
  assert.equal(begun, 200);
  const page = new URL(url).searchParams;
  assert.equal(page.get("redirect_uri"), "https://chat.example/callback");
  challenge = page.get("code_challenge");

  const answer = new URLSearchParams({ state: page.get("state"), iss: issuer, code: "code" });
  const back = await fetch(`${base}/callback?${answer}`, { redirect: "manual" });
  assert.equal(back.status, 303);
  const [, code] = back.headers.get("location").match(/^musubi:\/\/member\?code=([0-9a-f]{64})$/);
  assert.ok(asked.includes("/oauth2/revoke"));
  assert.equal((await post("/v1/member/finish", { code, verifier: "cd".repeat(32) }))[0], 410);
  assert.equal((await post("/v1/member/finish", { code, verifier }))[0], 410, "one try");

  // Once more, all the way.
  const again = new URL((await post("/v1/member/start", { challenge: sha(verifier, "hex") }))[1].url).searchParams;
  challenge = again.get("code_challenge");
  const went = await fetch(`${base}/callback?${new URLSearchParams({ state: again.get("state"), iss: issuer, code: "code" })}`, { redirect: "manual" });
  const [status, ticket] = await post("/v1/member/finish", { code: went.headers.get("location").split("code=")[1], verifier });
  assert.equal(status, 200);
  assert.equal(ticket.user, null);
  assert.match(ticket.ticket, /^[0-9a-f]{64}$/);
});
