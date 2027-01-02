// The numbers of the day reach TACHYON Field from the Worker: its alarm counts, and its requests go
// out by JavaScript. What is counted is in tests/figures.rs.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const port = 8811;

test("the alarm sends the figures of today", async (t) => {
  let tell;
  const asked = new Promise((resolve) => (tell = resolve));
  const field = createServer(async (request, answer) => {
    let body = "";
    for await (const part of request) body += part;
    // Tachyon is asked for a pass first. It is played by the same server.
    if (request.url === "/v1/auth/workload-identities/token/exchange") {
      const { subjectToken, ...rest } = JSON.parse(body);
      assert.deepEqual([subjectToken, rest.appId, rest.operatorId], ["signed-by-cloudflare", "app_1", "tn_1"]);
      return answer.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ tokenType: "Bearer", accessToken: "only-sends" }));
    }
    answer.writeHead(204).end();
    tell({ method: request.method, url: request.url, headers: request.headers, body: JSON.parse(body) });
  });
  field.listen(0, "127.0.0.1");
  await once(field, "listening");

  const dir = mkdtempSync(join(tmpdir(), "figures-"));
  const server = spawn(join(import.meta.dirname, "chat-server.mjs"), {
    env: {
      ...process.env, BIND: `127.0.0.1:${port}`, DATABASE_PATH: join(dir, "server.db"),
      FIELD_URL: `http://127.0.0.1:${field.address().port}`, TACHYON_HOST: `http://127.0.0.1:${field.address().port}`, FIELD_TENANT_ID: "tn_1", TACHYON_APP_ID: "app_1",
    },
    stdio: ["ignore", "ignore", "inherit"],
  });
  t.after(async () => {
    server.kill();
    await once(server, "exit");
    rmSync(dir, { recursive: true });
    field.closeAllConnections();
    field.close();
  });
  // The first request wakes the server, and that arranges the first alarm.
  for (let i = 0; i < 100 && !(await fetch(`http://127.0.0.1:${port}/health`).catch(() => null)); i++) await new Promise((r) => setTimeout(r, 100));

  const { method, url, headers, body } = await Promise.race([asked, new Promise((_, no) => setTimeout(no, 20_000, new Error("nothing was sent")))]);
  assert.deepEqual([method, url, headers.authorization, headers["x-operator-id"]], ["PUT", "/v1/erp/app-figures", "Bearer only-sends", "tn_1"]);
  assert.equal(body.app.key, "neutrino");
  const today = new Date(Date.now() + 9 * 3_600_000).toISOString().slice(0, 10);
  assert.deepEqual(body.figures.find((f) => f.item === "新しい登録"), { day: today, item: "新しい登録", value: 0 });
});
