import { AsyncLocalStorage } from 'node:async_hooks';

function failure(code, message) {
  return Object.assign(new Error(message), { code });
}

function cloneAction(value, seen = new Set()) {
  if (value === null || ['string', 'boolean'].includes(typeof value)) return value;
  if (typeof value === 'number' && Number.isFinite(value)) return value;
  if (typeof value !== 'object' || seen.has(value)) {
    throw failure('INVALID_CONTROL_ACTION', 'Action must contain finite JSON data');
  }

  const array = Array.isArray(value);
  const prototype = Object.getPrototypeOf(value);
  if (array ? prototype !== Array.prototype
    : prototype !== Object.prototype && prototype !== null) {
    throw failure('INVALID_CONTROL_ACTION', 'Action must not contain collection or class instances');
  }
  seen.add(value);
  const keys = Object.keys(value);
  if (array && (keys.length !== value.length
    || keys.some((key, index) => key !== String(index)))) {
    seen.delete(value);
    throw failure('INVALID_CONTROL_ACTION', 'Action arrays must be dense JSON arrays');
  }
  const result = array ? [] : {};
  for (const key of keys) {
    const descriptor = Object.getOwnPropertyDescriptor(value, key);
    if (!descriptor || !Object.hasOwn(descriptor, 'value')) {
      seen.delete(value);
      throw failure('INVALID_CONTROL_ACTION', 'Action data must not contain accessors');
    }
    Object.defineProperty(result, key, {
      value: cloneAction(descriptor.value, seen),
      enumerable: true,
      configurable: true,
      writable: true,
    });
  }
  seen.delete(value);
  return result;
}

export function createControlSession({ releaseInput = () => {}, maxOperations = 1024 } = {}) {
  if (typeof releaseInput !== 'function') {
    throw new TypeError('releaseInput must be a function');
  }
  if (!Number.isSafeInteger(maxOperations) || maxOperations < 1) {
    throw new TypeError('maxOperations must be a positive safe integer');
  }

  let epoch = 0;
  let owner = 'human';
  let agentId = null;
  const issuedLeases = new WeakSet();
  const queue = [];
  const running = new Set();
  const activeInputs = new Map();
  const executionTickets = new WeakMap();
  const operations = new Map();
  const pendingOperations = new Set();
  const operationQueue = [];
  let operationRunning = false;
  const executorContext = new AsyncLocalStorage();

  function stableJson(value) {
    if (Array.isArray(value)) return `[${value.map(stableJson).join(',')}]`;
    if (value && typeof value === 'object') {
      return `{${Object.keys(value).sort().map(key =>
        `${JSON.stringify(key)}:${stableJson(value[key])}`).join(',')}}`;
    }
    return JSON.stringify(value);
  }

  function freezeTree(value) {
    if (value && typeof value === 'object' && !Object.isFrozen(value)) {
      Object.freeze(value);
      for (const child of Object.values(value)) freezeTree(child);
    }
    return value;
  }

  function inputKey(input) {
    if (input.type === 'key' && typeof input.code === 'string') {
      return `key:${input.code}`;
    }
    if (input.type === 'touch' && Number.isSafeInteger(input.pointerId)) {
      return `touch:${input.pointerId}`;
    }
    throw new TypeError('input must identify a key code or touch pointer');
  }

  function issueLease() {
    const lease = Object.freeze(
      owner === 'agent' ? { owner, agentId, epoch } : { owner, epoch },
    );
    issuedLeases.add(lease);
    return lease;
  }

  function validate(lease) {
    return lease !== null && typeof lease === 'object'
      && issuedLeases.has(lease)
      && lease.owner === owner
      && lease.epoch === epoch
      && (owner !== 'agent' || lease.agentId === agentId);
  }

  function releaseActiveInputs() {
    const failures = [];
    let released = 0;
    for (const [key, input] of activeInputs) {
      try {
        releaseInput(input);
        activeInputs.delete(key);
        released += 1;
      } catch (error) {
        failures.push(error);
      }
    }
    if (failures.length > 0) {
      throw Object.assign(new AggregateError(failures, 'One or more inputs could not be released'), {
        code: 'INPUT_RELEASE_FAILED',
      });
    }
    return released;
  }

  function takeoverByHuman() {
    if (owner === 'agent') {
      owner = 'human';
      agentId = null;
      epoch += 1;
      for (const queued of queue) {
        queued.status = 'invalidated';
        queued.action = null;
      }
      queue.length = 0;
      for (const action of running) {
        action.status = 'invalidated';
        action.action = null;
        executionTickets.get(action).state.action = null;
      }
      running.clear();
      for (const record of [...pendingOperations]) record.interrupt();
    }
    releaseActiveInputs();
    return issueLease();
  }

  function pumpOperations() {
    if (operationRunning) return;
    while (operationQueue.length > 0) {
      const record = operationQueue.shift();
      if (record.state === 'settled') continue;
      if (!validate(record.lease)) {
        record.interrupt();
        continue;
      }
      operationRunning = true;
      record.state = 'starting';
      Promise.resolve().then(() => {
        if (record.state === 'settled') return;
        if (!validate(record.lease)) {
          record.interrupt();
          return;
        }
        record.state = 'dispatched';
        if (record.timeoutMs !== undefined) {
          record.timer = setTimeout(() => {
            record.finish(Object.freeze({ status: 'timeout' }));
          }, record.timeoutMs);
        }
        const context = { active: true };
        return executorContext.run(context, async () => {
          try {
            return await record.execute(record.action, Object.freeze({
              get active() {
                return record.state !== 'settled';
              },
            }));
          } finally {
            context.active = false;
          }
        });
      })
        .then(result => {
          if (record.state !== 'settled') record.finish(freezeTree(cloneAction(result)));
        })
        .catch(() => record.finish(Object.freeze({ status: 'unknown-result' })))
        .finally(() => {
          operationRunning = false;
          pumpOperations();
        });
      return;
    }
  }

  return Object.freeze({
    acquireAgent(nextAgentId) {
      if (owner === 'agent') {
        throw failure('CONTROL_ALREADY_LEASED', 'An agent already owns control');
      }
      if (typeof nextAgentId !== 'string' || nextAgentId.trim() === '') {
        throw new TypeError('agentId must be a non-empty string');
      }
      owner = 'agent';
      agentId = nextAgentId;
      epoch += 1;
      return issueLease();
    },

    validate,

    async executeOperation({ lease, callerId, operationId, action, execute, timeoutMs }) {
      if (executorContext.getStore()?.active) {
        throw failure('REENTRANT_OPERATION', 'An executor cannot schedule operations on its own session');
      }
      if (!validate(lease) || lease.owner !== 'agent') {
        throw failure('STALE_CONTROL_LEASE', 'An active agent lease is required');
      }
      if (typeof callerId !== 'string' || callerId.trim() === ''
        || typeof operationId !== 'string' || operationId.trim() === ''
        || typeof execute !== 'function') {
        throw new TypeError('callerId, operationId, and execute are required');
      }
      if (timeoutMs !== undefined
        && (!Number.isSafeInteger(timeoutMs) || timeoutMs < 1 || timeoutMs > 2_147_483_647)) {
        throw failure('INVALID_OPERATION_TIMEOUT', 'timeoutMs must be a positive 32-bit integer');
      }
      const safeAction = freezeTree(cloneAction(action));
      const key = `${callerId.length}:${callerId}${operationId}`;
      const digest = stableJson({ action: safeAction, timeoutMs: timeoutMs ?? null });
      const existing = operations.get(key);
      if (existing) {
        if (existing.digest !== digest) {
          throw failure('OPERATION_ID_CONFLICT', 'operationId was used with different parameters');
        }
        return existing.promise;
      }
      if (operations.size >= maxOperations) {
        throw failure('OPERATION_CAPACITY', 'The session operation ledger is full');
      }

      let resolveResult;
      const record = {
        digest, lease, action: safeAction, execute, timeoutMs,
        state: 'queued', promise: null, timer: null,
        interrupt: null, finish: null,
      };
      record.promise = new Promise(resolve => { resolveResult = resolve; });
      function finish(result) {
        if (record.state === 'settled') return;
        if (record.timer !== null) {
          clearTimeout(record.timer);
          record.timer = null;
        }
        record.state = 'settled';
        pendingOperations.delete(record);
        record.interrupt = null;
        record.action = null;
        record.execute = null;
        resolveResult(result);
      }
      function interrupt() {
        finish(Object.freeze({
          status: record.state === 'dispatched' ? 'unknown-result' : 'cancelled',
        }));
      }
      record.finish = finish;
      record.interrupt = interrupt;
      operations.set(key, record);
      pendingOperations.add(record);
      operationQueue.push(record);
      pumpOperations();
      return record.promise;
    },

    cancelOperation({ callerId, operationId }) {
      if (typeof callerId !== 'string' || typeof operationId !== 'string') return false;
      const key = `${callerId.length}:${callerId}${operationId}`;
      const record = operations.get(key);
      if (!record || record.state === 'settled') return false;
      record.interrupt();
      return true;
    },

    enqueue(lease, action) {
      if (!validate(lease)) {
        throw failure('STALE_CONTROL_LEASE', 'The control lease is stale');
      }
      const queued = {
        lease,
        action: freezeTree(cloneAction(action)),
        status: 'queued',
      };
      queue.push(queued);
      return Object.freeze({
        get status() {
          return queued.status;
        },
      });
    },

    takeNext() {
      while (queue.length > 0) {
        const queued = queue.shift();
        if (queued.lease.epoch !== epoch || owner !== 'agent') {
          queued.status = 'invalidated';
          queued.action = null;
          continue;
        }
        queued.status = 'running';
        running.add(queued);
        const state = { action: queued.action };
        const ticket = Object.freeze({
          get action() {
            return state.action;
          },
          get status() {
            return queued.status;
          },
        });
        executionTickets.set(queued, { state, ticket });
        return ticket;
      }
      return null;
    },

    complete(ticket) {
      if (ticket === null || typeof ticket !== 'object') return false;
      for (const queued of running) {
        const execution = executionTickets.get(queued);
        if (execution.ticket !== ticket) continue;
        running.delete(queued);
        if (queued.status !== 'invalidated') queued.status = 'completed';
        queued.action = null;
        execution.state.action = null;
        return true;
      }
      return false;
    },

    press(lease, input) {
      if (!validate(lease)) {
        throw failure('STALE_CONTROL_LEASE', 'The control lease is stale');
      }
      if (input === null || typeof input !== 'object' || Array.isArray(input)) {
        throw new TypeError('input must be an object');
      }
      const key = inputKey(input);
      if (activeInputs.has(key)) {
        throw failure('INPUT_ALREADY_ACTIVE', 'The input is already active');
      }
      activeInputs.set(key, structuredClone(input));
    },

    takeoverByHuman,

    retryInputReleases() {
      return releaseActiveInputs();
    },

    get activeInputCount() {
      return activeInputs.size;
    },
  });
}
