import test from 'node:test';
import assert from 'node:assert/strict';
import { createCommandService } from '../src/command-service.mjs';
import { createControlSession } from '../src/control-session.mjs';
import { createPermissionGrantStore } from '../src/permission-grants.mjs';

function issueGrant(grantStore, ownerId, scopes, sessions = ['session-1']) {
  return grantStore.issue({
    ownerId,
    scopes,
    sessions,
    ttlMs: 60_000,
  });
}

function setup(overrides = {}) {
  const calls = [];
  const grantStore = overrides.grantStore ?? createPermissionGrantStore();
  const service = createCommandService({
    grantStore,
    resolveSession: id => id === 'session-1' ? { id } : null,
    commands: {
      get_device_info: {
        scope: 'device.read',
        mutating: false,
        execute: async ({ session }) => ({ deviceId: session.id, model: 'Pixel' }),
      },
      tap: {
        scope: 'device.input',
        mutating: false,
        execute: async ({ session, args }) => {
          calls.push({ sessionId: session.id, args });
          return { status: 'accepted' };
        },
      },
    },
    ...overrides,
  });
  return { service, calls, grantStore };
}

test('routes GUI and MCP calls through the same command and session policy', async () => {
  const { service, calls, grantStore } = setup();
  const grant = issueGrant(grantStore, 'caller-1', ['device.read', 'device.input']);

  const gui = await service.invoke({
    surface: 'gui',
    grantToken: grant.token,
    callerId: 'caller-1',
    sessionId: 'session-1',
    name: 'tap',
    args: { x: 12, y: 20 },
  });
  const mcp = await service.invoke({
    surface: 'mcp',
    grantToken: grant.token,
    callerId: 'caller-1',
    sessionId: 'session-1',
    name: 'get_device_info',
    args: {},
  });

  assert.deepEqual(gui, { status: 'accepted' });
  assert.deepEqual(mcp, { deviceId: 'session-1', model: 'Pixel' });
  assert.deepEqual(calls, [{ sessionId: 'session-1', args: { x: 12, y: 20 } }]);
});

test('rejects commands outside the caller grant before resolving or executing', async () => {
  let executions = 0;
  let resolutions = 0;
  const { service, grantStore } = setup({
    resolveSession: () => {
      resolutions += 1;
      return { id: 'session-1' };
    },
    commands: {
      tap: { scope: 'device.input', mutating: false, execute: () => { executions += 1; } },
    },
  });
  const grant = issueGrant(grantStore, 'caller-1', ['device.read'], ['session-1']);

  await assert.rejects(service.invoke({
    surface: 'mcp',
    grantToken: grant.token,
    callerId: 'caller-1',
    sessionId: 'session-1',
    name: 'tap',
    args: {},
  }), { code: 'PERMISSION_REQUIRED' });

  assert.equal(resolutions, 0);
  assert.equal(executions, 0);
});

test('rejects fabricated caller identity and revoked grants for invocation and cancellation', async () => {
  const context = setupControlledCommand();
  const request = {
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: 'caller-forged',
    sessionId: 'session-1',
    name: 'tap',
    operationId: 'forged-caller',
    args: { x: 1 },
  };

  await assert.rejects(context.service.invoke(request), { code: 'PERMISSION_REQUIRED' });
  assert.throws(() => context.service.cancelOperation({
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: 'caller-forged',
    sessionId: 'session-1',
    operationId: 'forged-caller',
  }), { code: 'PERMISSION_REQUIRED' });

  assert.equal(context.grantStore.revoke(context.grantToken, context.callerId), true);
  await assert.rejects(context.service.invoke({
    ...request,
    callerId: context.callerId,
    operationId: 'revoked-grant',
  }), { code: 'PERMISSION_REQUIRED' });
  assert.throws(() => context.service.cancelOperation({
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    operationId: 'revoked-grant',
  }), { code: 'PERMISSION_REQUIRED' });
  assert.equal(context.executions, 0);
});

test('maps permission store failures to a privacy-safe internal error', async () => {
  const { service } = setup({
    grantStore: {
      resolve() { throw new Error('private permission database path'); },
    },
  });

  await assert.rejects(service.invoke({
    surface: 'gui',
    grantToken: 'token',
    callerId: 'caller-1',
    sessionId: 'session-1',
    name: 'get_device_info',
  }), error => error.code === 'INTERNAL_ERROR'
    && !error.message.includes('private'));
});

test('normalizes session resolver failures during cancellation', () => {
  const context = setupControlledCommand();
  const service = createCommandService({
    grantStore: context.grantStore,
    resolveSession() { throw new Error('private session path'); },
    resolveLease: () => context.lease,
    commands: {
      tap: {
        scope: 'device.input',
        mutating: true,
        execute: () => ({ status: 'accepted' }),
      },
    },
  });

  assert.throws(() => service.cancelOperation({
    surface: 'gui',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    operationId: 'cancel-resolver-error',
  }), error => error.code === 'INTERNAL_ERROR'
    && !error.message.includes('private'));
});

test('requires an explicit grant-authorized session and does not fall back', async () => {
  const { service, grantStore } = setup();
  const grant = issueGrant(grantStore, 'caller-1', ['device.read'], ['session-1']);
  await assert.rejects(service.invoke({
    surface: 'gui',
    grantToken: grant.token,
    callerId: 'caller-1',
    name: 'get_device_info',
    args: {},
  }), { code: 'INVALID_ARGUMENT' });
  await assert.rejects(service.invoke({
    surface: 'mcp',
    grantToken: grant.token,
    callerId: 'caller-1',
    sessionId: 'session-2',
    name: 'get_device_info',
    args: {},
  }), { code: 'PERMISSION_REQUIRED' });
});

test('maps command failures to the shared structured error contract', async () => {
  const { service, grantStore } = setup({
    commands: {
      get_device_info: {
        scope: 'device.read',
        mutating: false,
        execute: () => { throw new Error('private D:\\Users\\Alice\\serial.txt'); },
      },
    },
  });
  const grant = issueGrant(grantStore, 'caller-1', ['device.read'], ['session-1']);
  const result = await service.invoke({
    surface: 'mcp',
    grantToken: grant.token,
    callerId: 'caller-1',
    sessionId: 'session-1',
    name: 'get_device_info',
    args: {},
  });

  assert.deepEqual(result, {
    isError: true,
    structuredContent: {
      code: 'INTERNAL_ERROR',
      category: 'internal',
      message: 'The command failed',
      source: 'command-service',
      retryable: false,
      recovery: 'Review the activity details and retry only after checking device state',
    },
  });
  assert.equal(JSON.stringify(result).includes('serial.txt'), false);
});

test('returns shared errors for GUI calls and missing sessions', async () => {
  const { service, grantStore } = setup({
    resolveSession: () => null,
  });
  const grant = issueGrant(grantStore, 'caller-1', ['device.read'], ['session-1']);
  const result = await service.invoke({
    surface: 'gui',
    grantToken: grant.token,
    callerId: 'caller-1',
    sessionId: 'session-1',
    name: 'get_device_info',
    args: {},
  });

  assert.deepEqual(result, {
    code: 'DEVICE_NOT_FOUND',
    category: 'connection',
    message: 'The requested device session is unavailable',
    source: 'command-service',
    retryable: true,
    recovery: 'Refresh connected devices and select an available session',
  });
});

test('detaches command arguments before handing them to an executor', async () => {
  let received;
  const { service, grantStore } = setup({
    commands: {
      tap: {
        scope: 'device.input',
        mutating: false,
        execute: ({ args }) => {
          received = args;
          return { status: 'accepted' };
        },
      },
    },
  });
  const grant = issueGrant(grantStore, 'caller-1', ['device.input'], ['session-1']);
  const args = { point: { x: 10, y: 20 } };
  await service.invoke({
    surface: 'gui',
    grantToken: grant.token,
    callerId: 'caller-1',
    sessionId: 'session-1',
    name: 'tap',
    args,
  });
  args.point.x = 99;

  assert.equal(received.point.x, 10);
  assert.ok(Object.isFrozen(received.point));
});

test('does not freeze the service-owned session object', async () => {
  const session = { id: 'session-1', active: true };
  let received;
  const { service, grantStore } = setup({
    resolveSession: () => session,
    commands: {
      inspect: {
        scope: 'device.read',
        mutating: false,
        execute: context => {
          received = context.session;
          return { active: context.session.active };
        },
      },
    },
  });
  const grant = issueGrant(grantStore, 'caller-1', ['device.read'], ['session-1']);
  await service.invoke({
    surface: 'gui',
    grantToken: grant.token,
    callerId: 'caller-1',
    sessionId: 'session-1',
    name: 'inspect',
    args: {},
  });

  assert.equal(received, session);
  assert.equal(Object.isFrozen(session), false);
  session.active = false;
});

test('normalizes session resolver failures without exposing exception data', async () => {
  const { service, grantStore } = setup({
    resolveSession: () => { throw new Error('D:\\private\\serial.txt'); },
  });
  const grant = issueGrant(grantStore, 'caller-1', ['device.read'], ['session-1']);
  await assert.rejects(service.invoke({
    surface: 'gui',
    grantToken: grant.token,
    callerId: 'caller-1',
    sessionId: 'session-1',
    name: 'get_device_info',
    args: {},
  }), error => {
    assert.equal(error.code, 'INTERNAL_ERROR');
    assert.equal(error.message, 'The command failed');
    assert.equal(error.message.includes('serial.txt'), false);
    return true;
  });
});

test('rejects malformed command definitions during service construction', () => {
  assert.throws(() => createCommandService({
    resolveSession: () => null,
    commands: { tap: { scope: 'device.input' } },
  }), { code: 'INVALID_COMMAND_SERVICE' });
  assert.throws(() => createCommandService({
    resolveSession: () => null,
    commands: {
      tap: { scope: 'device.input', execute() {} },
    },
  }), { code: 'INVALID_COMMAND_SERVICE' });
});

function setupControlledCommand({
  grantStore = createPermissionGrantStore(),
  executeCommand,
} = {}) {
  const control = createControlSession();
  let lease = control.acquireAgent('agent-a');
  let executions = 0;
  const service = createCommandService({
    grantStore,
    resolveSession: id => id === 'session-1'
      ? { id, controlSession: control }
      : null,
    resolveLease: () => lease,
    commands: {
      tap: {
        scope: 'device.input',
        mutating: true,
        execute: async context => {
          executions += 1;
          return executeCommand
            ? executeCommand(context)
            : { tapped: context.args.x };
        },
      },
    },
  });
  const grant = issueGrant(grantStore, 'caller-a', ['device.input']);
  return {
    service,
    control,
    grantStore,
    get lease() { return lease; },
    get executions() { return executions; },
    acquireLease() { lease = control.acquireAgent('agent-a'); return lease; },
    grantToken: grant.token,
    callerId: grant.ownerId,
  };
}

test('rejects expired grants for invocation and cancellation', async () => {
  let now = 1000;
  let tokenId = 0;
  const grantStore = createPermissionGrantStore({
    now: () => now,
    createToken: () => `controlled-${++tokenId}`,
  });
  const context = setupControlledCommand({ grantStore });
  now += 60_000;

  await assert.rejects(context.service.invoke({
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    name: 'tap',
    operationId: 'expired-invoke',
    args: { x: 1 },
  }), { code: 'PERMISSION_REQUIRED' });
  assert.throws(() => context.service.cancelOperation({
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    operationId: 'expired-cancel',
  }), { code: 'PERMISSION_REQUIRED' });
  assert.equal(context.executions, 0);
});

test('serializes mutating commands through the session lease and operation ledger', async () => {
  const context = setupControlledCommand();
  const request = {
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    name: 'tap',
    operationId: 'operation-1',
    args: { x: 12 },
  };

  const [first, duplicate] = await Promise.all([
    context.service.invoke(request),
    context.service.invoke(request),
  ]);
  assert.deepEqual(first, { tapped: 12 });
  assert.deepEqual(duplicate, first);
  assert.equal(context.executions, 1);
});

test('rejects a mutating command without a valid session lease', async () => {
  const context = setupControlledCommand();
  context.control.takeoverByHuman();

  await assert.rejects(context.service.invoke({
    surface: 'gui',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    name: 'tap',
    operationId: 'operation-after-takeover',
    args: { x: 12 },
  }), { code: 'STALE_CONTROL_LEASE' });
  assert.equal(context.executions, 0);
});

test('requires operationId for mutating commands', async () => {
  const context = setupControlledCommand();
  await assert.rejects(context.service.invoke({
    surface: 'gui',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    name: 'tap',
    args: { x: 12 },
  }), { code: 'INVALID_ARGUMENT' });
  assert.equal(context.executions, 0);
});

test('queued mutating commands do not dispatch after human takeover', async () => {
  const context = setupControlledCommand();
  let release;
  const first = context.service.invoke({
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    name: 'tap',
    operationId: 'first',
    args: { x: 1 },
  });
  const second = context.service.invoke({
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    name: 'tap',
    operationId: 'second',
    args: { x: 2 },
  });
  context.control.takeoverByHuman();

  assert.deepEqual(await second, { status: 'cancelled' });
  assert.equal(context.executions, 0);
  release?.();
  assert.deepEqual(await first, { status: 'cancelled' });
});

test('does not dispatch a queued command after its permission grant is revoked', async () => {
  let releaseFirst;
  let firstStarted;
  const started = new Promise(resolve => { firstStarted = resolve; });
  const context = setupControlledCommand({
    executeCommand: async ({ args }) => {
      if (args.x === 1) {
        firstStarted();
        await new Promise(resolve => { releaseFirst = resolve; });
      }
      return { tapped: args.x };
    },
  });
  const first = context.service.invoke({
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    name: 'tap',
    operationId: 'grant-revoke-blocker',
    args: { x: 1 },
  });
  await started;
  const second = context.service.invoke({
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    name: 'tap',
    operationId: 'grant-revoke-queued',
    args: { x: 2 },
  });
  assert.equal(context.grantStore.revoke(context.grantToken, context.callerId), true);
  releaseFirst({ status: 'completed' });
  assert.deepEqual(await first, { tapped: 1 });
  assert.deepEqual(await second, { status: 'cancelled' });
  assert.equal(context.executions, 1);
});

test('cancels only operations owned by the grant and explicit session', async () => {
  const context = setupControlledCommand();
  let release;
  context.service.commands;
  const pending = context.control.executeOperation({
    lease: context.lease,
    callerId: context.callerId,
    operationId: 'cancel-me',
    action: { command: 'tap', args: { x: 5 } },
    execute: () => new Promise(resolve => { release = resolve; }),
  });
  await new Promise(resolve => setImmediate(resolve));

  assert.equal(context.service.cancelOperation({
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    operationId: 'cancel-me',
  }), true);
  assert.throws(() => context.service.cancelOperation({
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: 'caller-b',
    sessionId: 'session-1',
    operationId: 'cancel-me',
  }), { code: 'PERMISSION_REQUIRED' });
  assert.equal(context.service.cancelOperation({
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    operationId: 'other-operation',
  }), false);
  assert.deepEqual(await pending, { status: 'unknown-result' });
  release({ status: 'completed' });
});

test('denies cancellation without grant scope for the selected session', () => {
  const context = setupControlledCommand();
  assert.throws(() => context.service.cancelOperation({
    surface: 'gui',
    grantToken: context.grantStore.issue({
      ownerId: 'caller-a',
      scopes: ['device.input'],
      sessions: ['other-session'],
      ttlMs: 60_000,
    }).token,
    callerId: context.callerId,
    sessionId: 'session-1',
    operationId: 'cancel-me',
  }), { code: 'PERMISSION_REQUIRED' });
});

test('allows a new explicit lease after human takeover', async () => {
  const context = setupControlledCommand();
  context.control.takeoverByHuman();
  context.acquireLease();

  const result = await context.service.invoke({
    surface: 'gui',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    name: 'tap',
    operationId: 'after-new-lease',
    args: { x: 22 },
  });

  assert.deepEqual(result, { tapped: 22 });
  assert.equal(context.executions, 1);
});

test('ignores caller-supplied lease and approval metadata in favor of the resolved grant', async () => {
  const context = setupControlledCommand();
  const result = await context.service.invoke({
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    name: 'tap',
    operationId: 'approval-mutation',
    args: { x: 12 },
    approval: { approved: true, scope: 'admin' },
    lease: { owner: 'agent', epoch: 999 },
  });
  assert.deepEqual(result, { tapped: 12 });
  assert.equal(context.executions, 1);
});

test('rejects getters and non-JSON array shapes without invoking accessors', async () => {
  const context = setupControlledCommand();
  let getterCalls = 0;
  const argsWithGetter = {};
  Object.defineProperty(argsWithGetter, 'x', {
    enumerable: true,
    get() {
      getterCalls += 1;
      return 12;
    },
  });
  await assert.rejects(context.service.invoke({
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    name: 'tap',
    operationId: 'getter-args',
    args: argsWithGetter,
  }), { code: 'INVALID_ARGUMENT' });
  assert.equal(getterCalls, 0);

  const sparse = [];
  sparse.length = 1;
  await assert.rejects(context.service.invoke({
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    name: 'tap',
    operationId: 'sparse-args',
    args: { values: sparse },
  }), { code: 'INVALID_ARGUMENT' });
  assert.equal(context.executions, 0);
});

test('preserves __proto__ in command arguments as inert JSON data', async () => {
  const context = setupControlledCommand();
  const args = JSON.parse('{"x":12,"__proto__":{"admin":true}}');
  const result = await context.service.invoke({
    surface: 'mcp',
    grantToken: context.grantToken,
    callerId: context.callerId,
    sessionId: 'session-1',
    name: 'tap',
    operationId: 'prototype-key',
    args,
  });

  assert.deepEqual(result, { tapped: 12 });
});
