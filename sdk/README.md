# @oxploy/app-services

TypeScript/JavaScript SDK for Oxploy app services (P24): analytics, errors, KV, blob, email and feature flags.

```js
import { OxployAppServices } from '@oxploy/app-services';
const sdk = new OxployAppServices({ baseUrl: 'https://panel.example.com', projectId: '...', token: 'oxs_...' });
await sdk.kvPut('greeting', 'hello');
console.log(await sdk.flagEnabled('new-ui', { subject: 'user-1' }));
```
