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
      const path = windows ? `\\\\.\\pipe\\${name}` : join(dir, `p${servers.length}.sock`);
      const requests = [];
      const server = createServer((socket) => {
        socket.on("error", () => socket.destroy());
        createInterface({ input: socket }).on("line", (line) => {
          const request = JSON.parse(line);
          requests.push(request);
          Promise.resolve(respond ? respond(request) : {
            ok: true,
            payload: JSON.stringify({ generation: token }),
          }).then(
            (response) => socket.end(response === undefined ? undefined : JSON.stringify(response) + "\n"),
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
      const receive = async () => {
        const { value } = await lines.next();
        assert.ok(value, "bridge exited without a reply");
        return JSON.parse(value);
      };
      const send = (chunk) => new Promise((resolve, reject) => {
        child.stdin.write(chunk, (error) => error ? reject(error) : resolve());
      });
      const rpc = async (method, params) => {
        await send(JSON.stringify({ jsonrpc: "2.0", id: ++id, method, params }) + "\n");
        const response = await receive();
        assert.equal(response.id, id);
        assert.ok(!response.error, response.error?.message);
        return response.result;
      };
      return Object.assign(rpc, { send, receive });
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

test("tool calls use their own id, name and arguments, not similarly named metadata", options, async (t) => {
  const ipc = await fixture(t);
  const mock = await ipc.listen("mock");
  await ipc.publish(mock.endpoint);
  const rpc = ipc.start();
  assert.ok(await rpc("initialize"));
  const args = { sessionId: "client-1", serial: "mock device \u2603" };
  const id = "req-雪";
  await rpc.send(JSON.stringify({
    jsonrpc: "2.0", method: "tools/call", params: {
      _meta: { id: "progress", name: "display label", arguments: { label: "progress" } },
      name: list.name, arguments: args,
    },
    id,
  }) + "\r\n");
  const response = await rpc.receive();
  assert.equal(response.id, id);
  assert.deepEqual(payload(response.result), { generation: "mock" });
  assert.deepEqual(mock.requests, [{
    token: "mock", tool: list.name, arguments: JSON.stringify(args),
  }]);
});

test("invalid request fields do not invoke the mock backend", options, async (t) => {
  const ipc = await fixture(t);
  const mock = await ipc.listen("mock");
  await ipc.publish(mock.endpoint);
  const rpc = ipc.start();
  for (const [request, id, code, message] of [
    [{ jsonrpc: "1.0", id: 4, method: "tools/call", params: list }, null, -32600, /invalid JSON-RPC/],
    [{ jsonrpc: "2.0", id: 5, method: "tools/call", params: { ...list, arguments: "not an object" } },
      5, -32602, /arguments must be a JSON object/],
  ]) {
    await rpc.send(JSON.stringify(request) + "\n");
    const response = await rpc.receive();
    assert.equal(response.id, id);
    assert.equal(response.error?.code, code);
    assert.match(response.error.message, message);
  }
  assert.deepEqual(mock.requests, []);
});

test("legacy ping answers locally and notifications have no reply", options, async (t) => {
  const ipc = await fixture(t);
  const rpc = ipc.start();
  assert.equal((await rpc("initialize", { protocolVersion: "2025-11-25" })).protocolVersion, "2025-11-25");
  await rpc.send('{"jsonrpc":"2.0","method":"notifications/initialized"}\n');
  assert.deepEqual(await rpc("ping"), {});
});

test("the stream recovers after an oversized line without dropping adjacent messages", options, async (t) => {
  const ipc = await fixture(t);
  const rpc = ipc.start();
  const before = '{"jsonrpc":"2.0","id":"before","method":"initialize"}\n';
  const after = '{"jsonrpc":"2.0","id":"after","method":"tools/list"}\n';
  // Split the long line across writes; it must produce only one framing error.
  await rpc.send(before + " ".repeat(1024 * 1024 + 1));
  await rpc.send(" \n" + after);
  assert.equal((await rpc.receive()).id, "before");
  const error = await rpc.receive();
  assert.equal(error.id, null);
  assert.match(error.error.message, /line exceeds max bytes/);
  const response = await rpc.receive();
  assert.equal(response.id, "after");
  assert.ok(response.result.tools.some(({ name }) => name === list.name));
});

test("current-generation replies stay valid JSON even for object-like text payloads", options, async (t) => {
  const ipc = await fixture(t);
  const mock = await ipc.listen("mock", () => ({ ok: true, payload: "{pending}" }));
  await ipc.publish(mock.endpoint);
  const rpc = ipc.start();
  assert.equal((await rpc("initialize", { protocolVersion: "2026-07-28" })).protocolVersion, "2026-07-28");
  const result = await rpc("tools/call", list);
  assert.deepEqual(result.content, [{ type: "text", text: "{pending}" }]);
  assert.deepEqual(result.structuredContent, { value: "{pending}" });
});

test("current-generation clients get structured success and actionable tool errors", options, async (t) => {
  const ipc = await fixture(t);
  const approval = "APPROVAL_REQUIRED: request=mock-1 · approve in GUI then retry";
  const mock = await ipc.listen("mock", ({ tool }) => tool === list.name
    ? { ok: true, payload: JSON.stringify({ devices: [] }, null, 2) }
    : { ok: false, payload: approval });
  await ipc.publish(mock.endpoint);
  const rpc = ipc.start();
  assert.ok(await rpc("initialize", { protocolVersion: "2026-07-28" }));
  const result = await rpc("tools/call", list);
  assert.deepEqual(result.structuredContent, { devices: [] });
  assert.deepEqual(payload(result), result.structuredContent);
  const denied = await rpc("tools/call", { name: "slate_get_capabilities" });
  assert.equal(denied.isError, true);
  assert.deepEqual(denied.content, [{ type: "text", text: approval }]);
  assert.deepEqual(mock.requests.map(({ tool }) => tool), [list.name, "slate_get_capabilities"]);
});
