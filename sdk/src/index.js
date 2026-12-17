/**
 * Oxploy App Services SDK (P24/SVC-006).
 * Covers analytics, errors, KV, blob, email and feature flags.
 */

export class OxployAppServices {
  /**
   * @param {{ baseUrl: string, projectId: string, token: string }} opts
   */
  constructor(opts) {
    this.baseUrl = String(opts.baseUrl || '').replace(/\/$/, '');
    this.projectId = String(opts.projectId);
    this.token = String(opts.token);
  }

  _headers(extra = {}) {
    return { 'authorization': `Bearer ${this.token}`, ...extra };
  }

  async _json(method, path, body) {
    const res = await fetch(`${this.baseUrl}${path}`, {
      method,
      headers: this._headers(body === undefined ? {} : { 'content-type': 'application/json' }),
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await res.text();
    let data;
    try { data = text ? JSON.parse(text) : null; } catch { data = text; }
    if (!res.ok) {
      const err = new Error(`Oxploy SDK ${method} ${path} failed: ${res.status}`);
      err.status = res.status;
      err.data = data;
      throw err;
    }
    return data;
  }

  // ---- Feature flags ----
  async flagsSnapshot({ environment = 'production', subject = '' } = {}) {
    const q = new URLSearchParams({ environment, subject });
    return this._json('GET', `/api/v1/app-services/v1/${this.projectId}/flags?${q}`);
  }

  async flagEnabled(key, opts = {}) {
    const snap = await this.flagsSnapshot(opts);
    return Boolean(snap?.evaluated?.[key]);
  }

  // ---- KV ----
  async kvGet(key) {
    return this._json('GET', `/api/v1/app-services/v1/${this.projectId}/kv/${encodeURIComponent(key)}`);
  }
  async kvPut(key, value, ttlSeconds) {
    const body = { value };
    if (ttlSeconds !== undefined) body.ttl_seconds = ttlSeconds;
    return this._json('PUT', `/api/v1/app-services/v1/${this.projectId}/kv/${encodeURIComponent(key)}`, body);
  }
  async kvDelete(key) {
    return this._json('DELETE', `/api/v1/app-services/v1/${this.projectId}/kv/${encodeURIComponent(key)}`);
  }
  async kvIncr(key, by = 1) {
    return this._json('POST', `/api/v1/app-services/v1/${this.projectId}/kv/${encodeURIComponent(key)}/incr`, { by });
  }
  async kvList() {
    return this._json('GET', `/api/v1/app-services/v1/${this.projectId}/kv`);
  }

  // ---- Blob ----
  async blobPut(key, data, contentType = 'application/octet-stream') {
    const res = await fetch(`${this.baseUrl}/api/v1/app-services/v1/${this.projectId}/blob/${encodeURIComponent(key)}`, {
      method: 'PUT',
      headers: this._headers({ 'content-type': contentType }),
      body: data,
    });
    const text = await res.text();
    const parsed = text ? JSON.parse(text) : null;
    if (!res.ok) throw new Error(`blobPut failed: ${res.status} ${text}`);
    return parsed;
  }
  async blobGet(key) {
    const res = await fetch(`${this.baseUrl}/api/v1/app-services/v1/${this.projectId}/blob/${encodeURIComponent(key)}`, {
      method: 'GET',
      headers: this._headers(),
    });
    if (!res.ok) throw new Error(`blobGet failed: ${res.status}`);
    const buf = await res.arrayBuffer();
    return { data: Buffer.from(buf), contentType: res.headers.get('content-type') || '' };
  }
  async blobList() {
    return this._json('GET', `/api/v1/app-services/v1/${this.projectId}/blob`);
  }
  async blobDelete(key) {
    return this._json('DELETE', `/api/v1/app-services/v1/${this.projectId}/blob/${encodeURIComponent(key)}`);
  }

  // ---- Email ----
  async emailSend({ to, subject, text, html, from, fromName }) {
    const body = { to, subject };
    if (text !== undefined) body.text = text;
    if (html !== undefined) body.html = html;
    if (from !== undefined) body.from = from;
    if (fromName !== undefined) body.from_name = fromName;
    return this._json('POST', `/api/v1/app-services/v1/${this.projectId}/email/send`, body);
  }

  // ---- Analytics (P23 ingest) ----
  async analyticsTrack(event, properties = {}, { environment = 'production' } = {}) {
    return this._json('POST', `/api/observability/ingest/analytics`, {
      project_id: this.projectId,
      environment,
      kind: 'custom',
      event_name: event,
      properties,
    });
  }

  // ---- Errors (P23 ingest) ----
  async errorsCapture({ message, stack, environment = 'production', level = 'error', meta = {} }) {
    return this._json('POST', `/api/observability/ingest/errors`, {
      project_id: this.projectId,
      environment,
      level,
      message,
      stack: stack || '',
      meta,
    });
  }
}

export default OxployAppServices;
