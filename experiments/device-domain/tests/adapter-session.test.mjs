import test from 'node:test';
import assert from 'node:assert/strict';
import { createControlSession } from '../src/control-session.mjs';
import { createAdapterSession } from '../src/adapter-session.mjs';

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

function setup(adapter) {
  const controlSession = createControlSession();
  const lease = controlSession.acquireAgent('test-agent');
  return {
    lease,
    controlSession,
    session: createAdapterSession({ controlSession, lease, callerId: 'test-grant', adapter }),
  };
}

test('recovers adapter before dispatching the next operation without replaying uncertain input', async () => {
  const recovery = deferred();
  const events = [];
  let firstDispatches = 0;
  const { session } = setup({
    async execute(action) {
      events.push(`execute:${action.id}`);
      if (action.id === 'uncertain') {
        firstDispatches += 1;
        throw new Error('connection lost after dispatch');
      }
      return { status: 'ok', id: action.id };
    },
    async recover() {
      events.push('recover:start');
      await recovery.promise;
      events.push('recover:complete');
    },
  });

  const uncertain = session.execute({ operationId: 'op-1', action: { id: 'uncertain' } });
  const next = session.execute({ operationId: 'op-2', action: { id: 'next' } });
  await new Promise(resolve => setImmediate(resolve));

  assert.deepEqual(events, ['execute:uncertain', 'recover:start']);
  recovery.resolve();
  assert.deepEqual(await uncertain, { status: 'unknown-result' });
  assert.deepEqual(await next, { status: 'ok', id: 'next' });
  assert.deepEqual(events, [
    'execute:uncertain',
    'recover:start',
    'recover:complete',
    'execute:next',
  ]);
  assert.equal(firstDispatches, 1);
});

test('fails closed for a queued operation invalidated by human takeover', async () => {
  const first = deferred();
  const events = [];
  const { controlSession, lease, session } = setup({
    async execute(action) {
      events.push(action.id);
      if (action.id === 'first') return first.promise;
      return { status: 'ok' };
    },
    async recover() {
      events.push('recover');
    },
  });

  const running = session.execute({ operationId: 'op-1', action: { id: 'first' } });
  const queued = session.execute({ operationId: 'op-2', action: { id: 'queued' } });
  await new Promise(resolve => setImmediate(resolve));
  controlSession.takeoverByHuman();

  assert.deepEqual(await queued, { status: 'cancelled' });
  first.resolve({ status: 'ok' });
  assert.deepEqual(await running, { status: 'unknown-result' });
  assert.deepEqual(events, ['first']);
  assert.equal(controlSession.validate(lease), false);
});

test('keeps the adapter unavailable after failed recovery until explicit recovery succeeds', async () => {
  const events = [];
  let recoveries = 0;
  const { session } = setup({
    async execute(action) {
      events.push(`execute:${action.id}`);
      if (action.id === 'disconnect') throw new Error('transport disconnected');
      return { status: 'ok', id: action.id };
    },
    async recover() {
      recoveries += 1;
      events.push(`recover:${recoveries}`);
      if (recoveries === 1) throw new Error('transport remains disconnected');
    },
  });

  assert.deepEqual(
    await session.execute({ operationId: 'op-1', action: { id: 'disconnect' } }),
    { status: 'unknown-result' },
  );
  assert.deepEqual(
    await session.execute({ operationId: 'op-2', action: { id: 'must-not-dispatch' } }),
    { status: 'adapter-unavailable' },
  );
  assert.deepEqual(events, ['execute:disconnect', 'recover:1']);

  assert.deepEqual(await session.recover({ operationId: 'recovery-1' }), {
    status: 'recovered',
  });
  assert.deepEqual(
    await session.execute({ operationId: 'op-3', action: { id: 'after-recovery' } }),
    { status: 'ok', id: 'after-recovery' },
  );
  assert.deepEqual(events, [
    'execute:disconnect',
    'recover:1',
    'recover:2',
    'execute:after-recovery',
  ]);
});

test('does not start adapter recovery after the control lease is taken over', async () => {
  const execution = deferred();
  const events = [];
  const { controlSession, session } = setup({
    execute() {
      events.push('execute');
      return execution.promise;
    },
    async recover() {
      events.push('recover');
    },
  });

  const pending = session.execute({ operationId: 'op-1', action: { id: 'in-flight' } });
  await new Promise(resolve => setImmediate(resolve));
  controlSession.takeoverByHuman();
  execution.reject(new Error('late transport error'));

  assert.deepEqual(await pending, { status: 'unknown-result' });
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(events, ['execute']);
});

test('does not treat rejected same-session reentrancy as an adapter failure', async () => {
  const controlSession = createControlSession();
  const lease = controlSession.acquireAgent('test-agent');
  const events = [];
  let session;
  session = createAdapterSession({
    controlSession,
    lease,
    callerId: 'test-grant',
    adapter: {
      async execute(action) {
        events.push(`execute:${action.id}`);
        await session.execute({
          operationId: 'nested',
          action: { id: 'nested' },
        });
      },
      async recover() {
        events.push('recover');
      },
    },
  });

  assert.deepEqual(
    await session.execute({ operationId: 'outer', action: { id: 'outer' } }),
    { status: 'rejected', code: 'REENTRANT_OPERATION' },
  );
  assert.deepEqual(events, ['execute:outer']);
});

test('serializes operations when the same adapter is shared by separate control sessions', async () => {
  const firstExecution = deferred();
  let active = 0;
  let maxActive = 0;
  const adapter = {
    async execute(action) {
      active += 1;
      maxActive = Math.max(maxActive, active);
      if (action.id === 'first') await firstExecution.promise;
      active -= 1;
      return { status: 'ok', id: action.id };
    },
    async recover() {},
  };

  const firstControl = createControlSession();
  const firstLease = firstControl.acquireAgent('first-agent');
  const firstSession = createAdapterSession({
    controlSession: firstControl,
    lease: firstLease,
    callerId: 'first-grant',
    adapter,
  });

  const secondControl = createControlSession();
  const secondLease = secondControl.acquireAgent('second-agent');
  const secondSession = createAdapterSession({
    controlSession: secondControl,
    lease: secondLease,
    callerId: 'second-grant',
    adapter,
  });

  const first = firstSession.execute({
    operationId: 'first-operation',
    action: { id: 'first' },
  });
  await new Promise(resolve => setImmediate(resolve));
  const second = secondSession.execute({
    operationId: 'second-operation',
    action: { id: 'second' },
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(active, 1);

  firstExecution.resolve();
  assert.deepEqual(await first, { status: 'ok', id: 'first' });
  assert.deepEqual(await second, { status: 'ok', id: 'second' });
  assert.equal(maxActive, 1);
});

test('does not dispatch a stale operation after waiting for a shared adapter', async () => {
  const firstExecution = deferred();
  const events = [];
  const adapter = {
    async execute(action) {
      events.push(action.id);
      if (action.id === 'first') await firstExecution.promise;
      return { status: 'ok', id: action.id };
    },
    async recover() {},
  };

  const firstControl = createControlSession();
  const firstLease = firstControl.acquireAgent('first-agent');
  const firstSession = createAdapterSession({
    controlSession: firstControl,
    lease: firstLease,
    callerId: 'first-grant',
    adapter,
  });

  const secondControl = createControlSession();
  const secondLease = secondControl.acquireAgent('second-agent');
  const secondSession = createAdapterSession({
    controlSession: secondControl,
    lease: secondLease,
    callerId: 'second-grant',
    adapter,
  });

  const first = firstSession.execute({
    operationId: 'first-operation',
    action: { id: 'first' },
  });
  await new Promise(resolve => setImmediate(resolve));
  const stale = secondSession.execute({
    operationId: 'stale-operation',
    action: { id: 'must-not-dispatch' },
  });
  await new Promise(resolve => setImmediate(resolve));
  secondControl.takeoverByHuman();
  assert.deepEqual(await stale, { status: 'unknown-result' });
  firstExecution.resolve();
  await first;
  await new Promise(resolve => setImmediate(resolve));

  assert.deepEqual(events, ['first']);
});

test('does not dispatch an operation that timed out while waiting for the shared adapter', async () => {
  const firstExecution = deferred();
  const events = [];
  const adapter = {
    async execute(action) {
      events.push(action.id);
      if (action.id === 'first') await firstExecution.promise;
      return { status: 'ok', id: action.id };
    },
    async recover() {},
  };
  const makeSession = (agentId, callerId) => {
    const controlSession = createControlSession();
    const lease = controlSession.acquireAgent(agentId);
    return {
      controlSession,
      session: createAdapterSession({ controlSession, lease, callerId, adapter }),
    };
  };
  const first = makeSession('agent-1', 'grant-1');
  const second = makeSession('agent-2', 'grant-2');

  const active = first.session.execute({
    operationId: 'active',
    action: { id: 'first' },
  });
  await new Promise(resolve => setImmediate(resolve));
  const expired = second.session.execute({
    operationId: 'expired',
    action: { id: 'must-not-dispatch' },
    timeoutMs: 5,
  });

  assert.deepEqual(await expired, { status: 'timeout' });
  firstExecution.resolve();
  await active;
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(events, ['first']);
});

test('does not dispatch an operation cancelled while waiting for the shared adapter', async () => {
  const firstExecution = deferred();
  const events = [];
  const adapter = {
    async execute(action) {
      events.push(action.id);
      if (action.id === 'first') await firstExecution.promise;
      return { status: 'ok', id: action.id };
    },
    async recover() {},
  };
  const makeSession = (agentId, callerId) => {
    const controlSession = createControlSession();
    const lease = controlSession.acquireAgent(agentId);
    return {
      controlSession,
      callerId,
      session: createAdapterSession({ controlSession, lease, callerId, adapter }),
    };
  };
  const first = makeSession('agent-1', 'grant-1');
  const second = makeSession('agent-2', 'grant-2');

  const active = first.session.execute({
    operationId: 'active',
    action: { id: 'first' },
  });
  await new Promise(resolve => setImmediate(resolve));
  const cancelled = second.session.execute({
    operationId: 'cancelled',
    action: { id: 'must-not-dispatch' },
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(second.controlSession.cancelOperation({
    callerId: second.callerId,
    operationId: 'cancelled',
  }), true);
  assert.deepEqual(await cancelled, { status: 'unknown-result' });

  firstExecution.resolve();
  await active;
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(events, ['first']);
});

test('shares failed-recovery availability across sessions using the same adapter', async () => {
  const events = [];
  const adapter = {
    async execute(action) {
      events.push(`execute:${action.id}`);
      throw new Error('transport unavailable');
    },
    async recover() {
      events.push('recover');
      throw new Error('recovery unavailable');
    },
  };
  const makeSession = (agentId, callerId) => {
    const controlSession = createControlSession();
    const lease = controlSession.acquireAgent(agentId);
    return createAdapterSession({ controlSession, lease, callerId, adapter });
  };
  const firstSession = makeSession('agent-1', 'grant-1');
  const secondSession = makeSession('agent-2', 'grant-2');

  assert.deepEqual(
    await firstSession.execute({ operationId: 'op-1', action: { id: 'first' } }),
    { status: 'unknown-result' },
  );
  assert.deepEqual(
    await secondSession.execute({ operationId: 'op-2', action: { id: 'must-not-dispatch' } }),
    { status: 'adapter-unavailable' },
  );
  assert.deepEqual(events, ['execute:first', 'recover']);
});

test('preserves unsupported and permission-required results with actionable reasons', async () => {
  const { session } = setup({
    async execute(action) {
      if (action.id === 'unsupported') {
        return { status: 'unsupported', reason: 'This device does not expose the capability' };
      }
      return { status: 'permission-required', reason: 'Enable Developer Mode on the device' };
    },
    async recover() {
      assert.fail('Capability outcomes must not trigger transport recovery');
    },
  });

  assert.deepEqual(
    await session.execute({ operationId: 'op-unsupported', action: { id: 'unsupported' } }),
    { status: 'unsupported', reason: 'This device does not expose the capability' },
  );
  assert.deepEqual(
    await session.execute({ operationId: 'op-permission', action: { id: 'permission' } }),
    { status: 'permission-required', reason: 'Enable Developer Mode on the device' },
  );
});

test('does not change adapter availability after an explicit capability restriction', async () => {
  const events = [];
  const { session } = setup({
    async execute(action) {
      events.push(action.id);
      if (action.id === 'unsupported') {
        return { status: 'unsupported', reason: 'Capability is absent on this device' };
      }
      return { status: 'completed' };
    },
    async recover() {
      events.push('recover');
    },
  });

  assert.deepEqual(
    await session.execute({ operationId: 'op-unsupported', action: { id: 'unsupported' } }),
    { status: 'unsupported', reason: 'Capability is absent on this device' },
  );
  assert.deepEqual(
    await session.execute({ operationId: 'op-supported', action: { id: 'supported' } }),
    { status: 'completed' },
  );
  assert.deepEqual(events, ['unsupported', 'supported']);
});

test('fails closed on capability outcomes without a nonempty recovery reason', async () => {
  const events = [];
  let executions = 0;
  const { session } = setup({
    async execute() {
      events.push('execute');
      executions += 1;
      if (executions > 1) return { status: 'ok' };
      return { status: 'permission-required', reason: '  ' };
    },
    async recover() {
      events.push('recover');
    },
  });

  assert.deepEqual(
    await session.execute({ operationId: 'op-invalid', action: { id: 'invalid' } }),
    { status: 'unknown-result' },
  );
  assert.deepEqual(
    await session.execute({ operationId: 'op-blocked', action: { id: 'blocked' } }),
    { status: 'ok' },
  );
  assert.deepEqual(events, ['execute', 'recover', 'execute']);
});

test('does not expose adapter exception details in operation results', async () => {
  const { session } = setup({
    async execute() {
      throw new Error('private device serial and filesystem path');
    },
    async recover() {},
  });

  const result = await session.execute({
    operationId: 'op-private-error',
    action: { id: 'failure' },
  });
  assert.deepEqual(result, { status: 'unknown-result' });
  assert.equal(JSON.stringify(result).includes('private'), false);
});

test('requires the adapter to provide execution and recovery operations', () => {
  const controlSession = createControlSession();
  const lease = controlSession.acquireAgent('test-agent');
  assert.throws(() => createAdapterSession({
    controlSession,
    lease,
    callerId: 'test-grant',
    adapter: { execute() {} },
  }), { code: 'INVALID_DEVICE_ADAPTER' });
});
