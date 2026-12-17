/**
 * Oxploy App Services SDK (P24/SVC-006).
 * Covers analytics, errors, KV, blob, email and feature flags.
 */

export type SdkOptions = { baseUrl: string; projectId: string; token: string };

export class OxployAppServices {
  baseUrl: string;
  projectId: string;
  token: string;

  constructor(opts: SdkOptions) {
    this.baseUrl = String(opts.baseUrl || '').replace(/\/$/, '');
    this.projectId = String(opts.projectId);
    this.token = String(opts.token);
  }

  private headers(extra: Record<string, string> = {}): Record<string, string> {
    return { authorization: `Bearer ${this.token}`, ...extra };
  }

  private async json<T = any>(method: string, path: string, body?: unknown): Promise<T> {
    const res = await fetch(`${this.baseUrl}${path}`, {
      method,
      headers: this.headers(body === undefined ? {} : { 'content-type': 'application/json' }),
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await res.text();
    let data: any;
    try { data = text ? JSON.parse(text) : null; } catch { data = text; }
    if (!res.ok) {
      const err: any = new Error(`Oxploy SDK ${method} ${path} failed: ${res.status}`);
      err.status = res.status;
      err.data = data;
      throw err;
    }
    return data as T;
  }

  async flagsSnapshot({ environment = 'production', subject = '' }: { environment?: string; subject?: string } = {}) {
    const q = new URLSearchParams({ environment, subject });
    return this.json<any>('GET', `/api/v1/app-services/v1/${this.projectId}/flags?${q}`);
  }

  async flagEnabled(key: string, opts: { environment?: string; subject?: string } = {}) {
    const snap = await this.flagsSnapshot(opts);
    return Boolean(snap?.evaluated?.[key]);
  }

  async kvGet(key: string) { return this.json<any>('GET', `/api/v1/app-services/v1/${this.projectId}/kv/${encodeURIComponent(key)}`); }
  async kvPut(key: string, value: string, ttlSeconds?: number) {
    const body: any = { value }; if (ttlSeconds !== undefined) body.ttl_seconds = ttlSeconds;
    return this.json<any>('PUT', `/api/v1/app-services/v1/${this.projectId}/kv/${encodeURIComponent(key)}`, body);
  }
  async kvDelete(key: string) { return this.json<any>('DELETE', `/api/v1/app-services/v1/${this.projectId}/kv/${encodeURIComponent(key)}`); }
  async kvIncr(key: string, by = 1) { return this.json<any>('POST', `/api/v1/app-services/v1/${this.projectId}/kv/${encodeURIComponent(key)}/incr`, { by }); }
  async kvList() { return this.json<any>('GET', `/api/v1/app-services/v1/${this.projectId}/kv`); }

  async blobPut(key: string, data: BodyInit, contentType = 'application/octet-stream') {
    const res = await fetch(`${this.baseUrl}/api/v1/app-services/v1/${this.projectId}/blob/${encodeURIComponent(key)}`, { method: 'PUT', headers: this.headers({ 'content-type': contentType }), body: data });
    const text = await res.text();
    const parsed = text ? JSON.parse(text) : null;
    if (!res.ok) throw new Error(`blobPut failed: ${res.status} ${text}`);
    return parsed;
  }
  async blobGet(key: string) {
    const res = await fetch(`${this.baseUrl}/api/v1/app-services/v1/${this.projectId}/blob/${encodeURIComponent(key)}`, { method: 'GET', headers: this.headers() });
    if (!res.ok) throw new Error(`blobGet failed: ${res.status}`);
    const buf = await res.arrayBuffer();
    return { data: Buffer.from(buf), contentType: res.headers.get('content-type') || '' };
  }
  async blobList() { return this.json<any>('GET', `/api/v1/app-services/v1/${this.projectId}/blob`); }
  async blobDelete(key: string) { return this.json<any>('DELETE', `/api/v1/app-services/v1/${this.projectId}/blob/${encodeURIComponent(key)}`); }

  async emailSend(input: { to: string; subject: string; text?: string; html?: string; from?: string; fromName?: string }) {
    const body: any = { to: input.to, subject: input.subject };
    if (input.text !== undefined) body.text = input.text;
    if (input.html !== undefined) body.html = input.html;
    if (input.from !== undefined) body.from = input.from;
    if (input.fromName !== undefined) body.from_name = input.fromName;
    return this.json<any>('POST', `/api/v1/app-services/v1/${this.projectId}/email/send`, body);
  }

  async analyticsTrack(event: string, properties: Record<string, unknown> = {}, { environment = 'production' }: { environment?: string } = {}) {
    return this.json<any>('POST', `/api/observability/ingest/analytics`, { project_id: this.projectId, environment, kind: 'custom', event_name: event, properties });
  }

  async errorsCapture(input: { message: string; stack?: string; environment?: string; level?: string; meta?: Record<string, unknown> }) {
    return this.json<any>('POST', `/api/observability/ingest/errors`, { project_id: this.projectId, environment: input.environment || 'production', level: input.level || 'error', message: input.message, stack: input.stack || '', meta: input.meta || {} });
  }
}

export default OxployAppServices;
