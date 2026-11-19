function failure(code, message) {
  return Object.assign(new Error(message), { code });
}

function validList(values, field) {
  if (!Array.isArray(values) || Object.getPrototypeOf(values) !== Array.prototype
    || values.length === 0) {
    throw failure('INVALID_PERMISSION_GRANT', `${field} must be a nonempty unique allowlist`);
  }
  const keys = Object.keys(values);
  if (keys.length !== values.length
    || keys.some((key, index) => key !== String(index))) {
    throw failure('INVALID_PERMISSION_GRANT', `${field} must be a dense plain list`);
  }
  const result = [];
  const seen = new Set();
  for (let index = 0; index < values.length; index += 1) {
    const descriptor = Object.getOwnPropertyDescriptor(values, String(index));
    if (!descriptor || !Object.hasOwn(descriptor, 'value')) {
      throw failure('INVALID_PERMISSION_GRANT', `${field} must contain data values`);
    }
    const value = descriptor.value;
    if (typeof value !== 'string' || value.trim() === '' || value === '*'
      || seen.has(value)) {
      throw failure('INVALID_PERMISSION_GRANT', `${field} must be a nonempty unique allowlist`);
    }
    seen.add(value);
    result.push(value);
  }
  return Object.freeze(result);
}

export function createPermissionGrantStore({
  now = Date.now,
  createToken = () => globalThis.crypto.randomUUID(),
  maxTtlMs = 60 * 60 * 1000,
} = {}) {
  if (typeof now !== 'function' || typeof createToken !== 'function'
    || !Number.isSafeInteger(maxTtlMs) || maxTtlMs < 1) {
    throw failure('INVALID_PERMISSION_GRANT', 'Grant store configuration is invalid');
  }

  const grants = new Map();
  const revokedTokens = new Set();

  function resolve(token) {
    if (typeof token !== 'string' || token.trim() === '' || revokedTokens.has(token)) {
      return null;
    }
    const grant = grants.get(token);
    if (!grant) return null;
    const timestamp = now();
    if (!Number.isFinite(timestamp) || timestamp >= grant.expiresAt) {
      grants.delete(token);
      revokedTokens.add(token);
      return null;
    }
    return grant;
  }

  return Object.freeze({
    issue({ ownerId, scopes, sessions, ttlMs } = {}) {
      if (typeof ownerId !== 'string' || ownerId.trim() === ''
        || !Number.isSafeInteger(ttlMs) || ttlMs < 1 || ttlMs > maxTtlMs) {
        throw failure('INVALID_PERMISSION_GRANT', 'Owner and bounded positive TTL are required');
      }
      const issuedAt = now();
      if (!Number.isFinite(issuedAt) || issuedAt < 0
        || !Number.isFinite(issuedAt + ttlMs)) {
        throw failure('INVALID_PERMISSION_GRANT', 'Grant timestamps must be finite');
      }
      const token = createToken();
      if (typeof token !== 'string' || token.trim() === ''
        || grants.has(token) || revokedTokens.has(token)) {
        throw failure('PERMISSION_GRANT_COLLISION', 'Grant token is invalid or already used');
      }
      const grant = Object.freeze({
        token,
        ownerId: ownerId.trim(),
        scopes: validList(scopes, 'scopes'),
        sessions: validList(sessions, 'sessions'),
        issuedAt,
        expiresAt: issuedAt + ttlMs,
      });
      grants.set(token, grant);
      return grant;
    },

    resolve,

    revoke(token, ownerId) {
      const grant = resolve(token);
      if (!grant || grant.ownerId !== ownerId) return false;
      grants.delete(token);
      revokedTokens.add(token);
      return true;
    },
  });
}
