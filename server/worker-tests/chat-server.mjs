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
const limit = (name, usual) => ({ namespace_id: name, simple: { limit: Number(process.env[name] ?? usual), period: 60 } });
const { SMS = "", RUST_LOG = "" } = process.env;
const server = new Miniflare(convertV4MiniflareOptions({
  name: "neutrino",
  host,
  port: Number(port),
  rootPath: build,
  modulesRoot: build,
  // The one to start from comes first.
  modules: ["index.js", ...readdirSync(build, { recursive: true }).filter((f) => /\.(js|wasm)$/.test(f) && f !== "index.js")]
    .map((f) => ({ type: f.endsWith(".js") ? "ESModule" : "CompiledWasm", path: join(build, f) })),
  compatibilityDate: "2026-12-01",
  durableObjects: { SERVER: { className: "Server", useSQLite: true } },
  r2Buckets: { FILES: "neutrino-files" },
  resourcePersistencePath: kept,
  ratelimits: { STRANGERS: limit("STRANGERS", 1e9), EVERYBODY: limit("EVERYBODY", 1e9) },
  bindings: { SMS, RUST_LOG: RUST_LOG.split(",")[0] },
  cf: false,
  log: new Log(LogLevel.WARN),
}));
await server.ready;
// The runtime is a program of its own. When this one is killed, its end of the pipe closes, and the runtime goes too.
spawn("sh", ["-c", `pid=$(pgrep -P ${process.pid} workerd); cat > /dev/null; kill $pid`], { stdio: ["pipe", "ignore", "ignore"], detached: true });

const end = async () => { await server.dispose(); process.exit(0); };
process.on("SIGTERM", end);
process.on("SIGINT", end);
