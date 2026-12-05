import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { mkdtemp, rename, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { test } from "node:test";

// Run against the freshly built bridge, never the real desktop or device.
const binary = process.env.SLATE_TEST_MCP_BRIDGE;
const options = { skip: !binary && "set SLATE_TEST_MCP_BRIDGE to the built bridge", timeout: 10_000 };
const windows = process.platform === "win32";

async function fixture(t) {
  const dir = await mkdtemp(join(tmpdir(), "slate-ipc-"));
  const servers = [];
  let child;
  t.after(async () => {
    if (child?.exitCode === null && child?.signalCode === null) {
      const exit = once(child, "exit");
      child.kill();
      await exit;
    }
    for (const server of servers) {
      server.close();
    }
    await rm(dir, { recursive: true, force: true });
  });
  const handshake = join(dir, "mcp-ipc.json");
  return {
    async listen(token, respond) {
      const name = `slate-mcp-test-${randomUUID()}`;
      const path = windows ? `\\\\.\\pipe\\${name}` : join(dir, `${name}.sock`);
      const requests = [];
      const server = createServer((socket) => {
        socket.on("error", () => socket.destroy());
        createInterface({ input: socket }).on("line", (line) => {
          requests.push(JSON.parse(line));
          Promise.resolve(respond?.()).then(
            () => socket.end(respond ? undefined : JSON.stringify({
              ok: true,
              payload: JSON.stringify({ generation: token }),
            }) + "\n"),
            (error) => socket.destroy(error),
          );
        });
      });
      const listening = once(server, "listening");
      server.listen(path);
      await listening;
      servers.push(server);
      return {
        endpoint: { version: 2, transport: windows ? "named-pipe" : "unix", path, token },
        requests,
      };
    },
    async publish(endpoint) {
      const temp = `${handshake}.tmp`;
      await writeFile(temp, JSON.stringify(endpoint));
      await rename(temp, handshake);
    },
    clear: () => rm(handshake),
    start() {
      child = spawn(binary, [], {
        env: { ...process.env, SLATE_MCP_IPC_DIR: dir },
        stdio: ["pipe", "pipe", "inherit"],
      });
      const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
      let id = 0;
      return async (method, params) => {
        child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: ++id, method, params }) + "\n");
        const { value } = await lines.next();
        assert.ok(value, "bridge exited without a reply");
        const response = JSON.parse(value);
        assert.equal(response.id, id);
        assert.ok(!response.error, response.error?.message);
        return response.result;
      };
    },
  };
}

const list = { name: "slate_list" };
const write = { name: "slate_tap", arguments: { x: 1, y: 2 } };
const payload = (result) => {
  assert.notEqual(result.isError, true, result.content?.[0]?.text);
  return JSON.parse(result.content[0].text);
};

test("a live bridge finds the next desktop endpoint even when started before the desktop", options, async (t) => {
  const ipc = await fixture(t);
  const rpc = ipc.start();
  assert.ok(await rpc("initialize"));
  assert.ok((await rpc("tools/list")).tools.length);
  assert.equal((await rpc("tools/call", list)).isError, true);

  const first = await ipc.listen("first");
  await ipc.publish(first.endpoint);
  assert.deepEqual(payload(await rpc("tools/call", list)), { generation: "first" });
  await ipc.clear();
  assert.equal((await rpc("tools/call", list)).isError, true);
  assert.equal(first.requests.length, 1, "a missing handshake must not use cached credentials");

  const second = await ipc.listen("second");
  await ipc.publish(second.endpoint);
  assert.deepEqual(payload(await rpc("tools/call", list)), { generation: "second" });
  assert.deepEqual(first.requests.map(({ token }) => token), ["first"]);
  assert.deepEqual(second.requests.map(({ token }) => token), ["second"]);
});

test("a write whose reply is lost during rotation is not replayed", options, async (t) => {
  const ipc = await fixture(t);
  const replacement = await ipc.listen("replacement");
  const first = await ipc.listen("first", () => ipc.publish(replacement.endpoint));
  await ipc.publish(first.endpoint);
  const rpc = ipc.start();
  const result = await rpc("tools/call", write);
  assert.equal(result.isError, true);
  assert.deepEqual(first.requests, [{
    token: "first", tool: write.name, arguments: JSON.stringify(write.arguments),
  }]);
  assert.equal(replacement.requests.length, 0, "the failed write must not be sent again");
  assert.deepEqual(payload(await rpc("tools/call", list)), { generation: "replacement" });
  assert.deepEqual(replacement.requests.map(({ tool }) => tool), [list.name]);
});
