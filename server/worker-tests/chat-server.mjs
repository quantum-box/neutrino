#!/usr/bin/env node
// Stands in for the program chat-server, so that the tests of the other parts also run against the
// Worker, in Cloudflare's own runtime on this computer:
//
//   (cd server && worker-build --release && cd worker-tests && npm ci)
//   cd vault && CHAT_SERVER="$PWD/../server/worker-tests/chat-server.mjs" cargo test
//
// It takes the same variables: BIND, SMS and DATABASE_PATH, which becomes a link to where the data
// of the object really is.
import { existsSync, mkdirSync, readdirSync, renameSync, symlinkSync, lstatSync } from "node:fs";
import { spawn } from "node:child_process";
import { dirname, join, resolve } from "node:path";
import { Miniflare, Log, LogLevel, convertV4MiniflareOptions } from "miniflare";

const build = resolve(import.meta.dirname, "../build");
const path = resolve(process.env.DATABASE_PATH);
const [host, port] = process.env.BIND.split(":");
const kept = join(dirname(path), "object");
const folder = join(kept, "do", "neutrino-Server");
// Follows from the name of the object, so it is always the same.
const file = join(folder, "ec74d264592b455e4ef3e456588ab9e34593e330335048d6b1b9bf3eaed78b5a.sqlite");
mkdirSync(folder, { recursive: true });
// Data to go on from.
if (existsSync(path) && !lstatSync(path).isSymbolicLink()) renameSync(path, file);
if (!existsSync(path)) symlinkSync(file, path);

// Unlimited here, unless a test is about just that: all requests come from the same address.
const { SMS = "", RUST_LOG = "", STRANGERS = "1000000000", EVERYBODY = "1000000000", TXCLOUD_ORIGIN_TOKEN = "" } = process.env;
const { PUBLIC_URL = "", MEMBER_ISSUER = "", MEMBER_CLIENT_ID = "", MEMBER_CLIENT_SECRET = "" } = process.env;
const { FIELD_URL = "", FIELD_TENANT_ID = "", TACHYON_APP_ID = "", TACHYON_HOST = "" } = process.env;
const { DESK_URL = "", COMPANY_ISSUER = "", COMPANY_CLIENT_ID = "", COMPANY_CLIENT_SECRET = "", OPERATORS = "" } = process.env;
// Cloudflare signs who the Worker is. Here, this one says it.
const identity = {
  name: "identity",
  modules: true,
  script: `import { WorkerEntrypoint } from "cloudflare:workers";
    export class Identity extends WorkerEntrypoint { getToken() { return "signed-by-cloudflare"; } }
    export default { fetch: () => new Response(null, { status: 404 }) };`,
  compatibilityDate: "2026-12-01",
};
const neutrino = {
  name: "neutrino",
  rootPath: build,
  modulesRoot: build,
  // The one to start from comes first.
  modules: ["index.js", ...readdirSync(build, { recursive: true }).filter((f) => /\.(js|wasm)$/.test(f) && f !== "index.js")]
    .map((f) => ({ type: f.endsWith(".js") ? "ESModule" : "CompiledWasm", path: join(build, f) })),
  compatibilityDate: "2026-12-01",
  durableObjects: { SERVER: { className: "Server", useSQLite: true } },
  r2Buckets: { FILES: "neutrino-files" },
  serviceBindings: { IDENTITY: { name: "identity", entrypoint: "Identity" } },
  bindings: { SMS, RUST_LOG: RUST_LOG.split(",")[0], STRANGERS, EVERYBODY, TXCLOUD_ORIGIN_TOKEN, PUBLIC_URL, MEMBER_ISSUER, MEMBER_CLIENT_ID, MEMBER_CLIENT_SECRET, DESK_URL, COMPANY_ISSUER, COMPANY_CLIENT_ID, COMPANY_CLIENT_SECRET, OPERATORS, FIELD_URL, FIELD_TENANT_ID, TACHYON_APP_ID, TACHYON_HOST },
};
const server = new Miniflare(convertV4MiniflareOptions({
  host,
  port: Number(port),
  resourcePersistencePath: kept,
  cf: false,
  log: new Log(LogLevel.WARN),
  workers: [neutrino, identity],
}));
await server.ready;
// The runtime is a program of its own. When this one is killed, its end of the pipe closes, and the runtime goes too.
spawn("sh", ["-c", `pid=$(pgrep -P ${process.pid} workerd); cat > /dev/null; kill $pid`], { stdio: ["pipe", "ignore", "ignore"], detached: true });

const end = async () => { await server.dispose(); process.exit(0); };
process.on("SIGTERM", end);
process.on("SIGINT", end);
