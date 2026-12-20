import { OxployAppServices } from './src/index.js';

const baseUrl = process.env.OXPLOY_BASE_URL;
const projectId = process.env.OXPLOY_PROJECT_ID;
const token = process.env.OXPLOY_TOKEN;
if (!baseUrl || !projectId || !token) throw new Error('missing OXPLOY_BASE_URL/OXPLOY_PROJECT_ID/OXPLOY_TOKEN');

const sdk = new OxployAppServices({ baseUrl, projectId, token });

// Flags
const snap = await sdk.flagsSnapshot({ environment: 'production', subject: 'sdk-user' });
if (typeof snap?.evaluated?.['new-ui'] !== 'boolean') throw new Error('flags snapshot missing evaluated.new-ui: ' + JSON.stringify(snap));

// KV
await sdk.kvPut('sdk-key', 'hello-sdk');
const got = await sdk.kvGet('sdk-key');
if (got.value !== 'hello-sdk') throw new Error('kv get mismatch: ' + JSON.stringify(got));
const incr = await sdk.kvIncr('sdk-counter', 2);
if (incr.value !== 2) throw new Error('kv incr mismatch: ' + JSON.stringify(incr));
await sdk.kvDelete('sdk-key');

// Blob (may be disabled; only check when enabled by caller)
if (process.env.OXPLOY_BLOB_ENABLED === '1') {
  await sdk.blobPut('sdk.txt', 'blob-data', 'text/plain');
  const b = await sdk.blobGet('sdk.txt');
  if (b.data.toString() !== 'blob-data') throw new Error('blob mismatch');
  await sdk.blobDelete('sdk.txt');
}

// Email (send may be disabled; only check when configured)
if (process.env.OXPLOY_EMAIL_ENABLED === '1') {
  const sent = await sdk.emailSend({ to: 'sdk@e2e.test', subject: 'sdk', text: 'from-sdk' });
  if (!sent?.id) throw new Error('email send missing id: ' + JSON.stringify(sent));
}

// Analytics + errors ingest (P23 endpoints)
try {
  await sdk.analyticsTrack('sdk-smoke', { source: 'sdk' });
} catch (e) {
  // analytics may be disabled by project settings; don't fail the whole smoke
  console.error('analyticsTrack warning:', e.message);
}
try {
  await sdk.errorsCapture({ message: 'sdk smoke error', stack: 'Error: sdk smoke', meta: { source: 'sdk' } });
} catch (e) {
  console.error('errorsCapture warning:', e.message);
}

console.log(JSON.stringify({ ok: true, flags: snap.evaluated }));
