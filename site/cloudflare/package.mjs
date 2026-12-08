import { copyFile, cp } from 'node:fs/promises';

const dist = new URL('../dist/', import.meta.url);
await cp(new URL('./home/', import.meta.url), new URL('_home/', dist), { recursive: true });
await copyFile(new URL('./worker.mjs', import.meta.url), new URL('_worker.js', dist));
