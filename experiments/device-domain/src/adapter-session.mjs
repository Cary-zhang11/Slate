import { AsyncLocalStorage } from 'node:async_hooks';

function failure(code, message) {
  return Object.assign(new Error(message), { code });
}

function validateAdapterResult(result) {
  if (!result || typeof result !== 'object' || Array.isArray(result)
    || typeof result.status !== 'string' || result.status.trim() === '') {
    throw failure('INVALID_ADAPTER_RESULT', 'Adapter returned an invalid result');
  }
  if (result.status === 'unsupported' || result.status === 'permission-required') {
    if (typeof result.reason !== 'string' || result.reason.trim() === '') {
      throw failure('INVALID_ADAPTER_RESULT', 'Capability failures require a recovery reason');
    }
  }
  return result;
}

const adapterLanes = new WeakMap();
const adapterOperationContext = new AsyncLocalStorage();

function withAdapterLane(adapter, operation) {
  const activeAdapters = adapterOperationContext.getStore();
  if (activeAdapters?.has(adapter)) {
    return Promise.resolve({ status: 'rejected', code: 'ADAPTER_REENTRANT_OPERATION' });
  }

  let lane = adapterLanes.get(adapter);
  if (!lane) {
    lane = { tail: Promise.resolve(), ready: true };
    adapterLanes.set(adapter, lane);
  }

  const previous = lane.tail;
  let release;
  lane.tail = new Promise(resolve => { release = resolve; });
  return previous.then(() => {
    const currentAdapters = new Set(activeAdapters ?? []);
    currentAdapters.add(adapter);
    return adapterOperationContext.run(currentAdapters, () => operation(lane));
  }).finally(release);
}

export function createAdapterSession({ controlSession, lease, callerId, adapter } = {}) {
  if (!controlSession || typeof controlSession.executeOperation !== 'function'
    || typeof controlSession.validate !== 'function'
    || !controlSession.validate(lease)
    || lease.owner !== 'agent'
    || typeof callerId !== 'string' || callerId.trim() === ''
    || !adapter || typeof adapter.execute !== 'function'
    || typeof adapter.recover !== 'function') {
    throw failure(
      'INVALID_DEVICE_ADAPTER',
      'An active agent lease, callerId, execute, and recover are required',
    );
  }

  async function run({ operationId, action, mode, timeoutMs }) {
    if (adapterOperationContext.getStore()?.has(adapter)) {
      throw failure(
        'ADAPTER_REENTRANT_OPERATION',
        'An adapter cannot schedule another operation through itself',
      );
    }
    return controlSession.executeOperation({
      lease,
      callerId,
      operationId,
      timeoutMs,
      action: { mode, action },
      execute: (request, operation) => withAdapterLane(adapter, async lane => {
        if (!operation.active || !controlSession.validate(lease)) {
          return { status: 'cancelled' };
        }
        if (request.mode === 'recover') {
          try {
            await adapter.recover();
            lane.ready = true;
            return { status: 'recovered' };
          } catch {
            lane.ready = false;
            return { status: 'recovery-failed' };
          }
        }
        if (!lane.ready) return { status: 'adapter-unavailable' };

        try {
          return validateAdapterResult(await adapter.execute(request.action));
        } catch (error) {
          if (error?.code === 'REENTRANT_OPERATION'
            || error?.code === 'ADAPTER_REENTRANT_OPERATION') {
            return { status: 'rejected', code: 'REENTRANT_OPERATION' };
          }
          lane.ready = false;
          if (!controlSession.validate(lease)) {
            return { status: 'unknown-result' };
          }
          try {
            await adapter.recover();
            lane.ready = true;
          } catch {
            lane.ready = false;
          }
          return { status: 'unknown-result' };
        }
      }),
    });
  }

  return Object.freeze({
    execute({ operationId, action, timeoutMs } = {}) {
      return run({ operationId, action, mode: 'execute', timeoutMs });
    },
    recover({ operationId, timeoutMs } = {}) {
      return run({ operationId, action: null, mode: 'recover', timeoutMs });
    },
  });
}
