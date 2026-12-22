#!/usr/bin/env node
// Sign the canonical artifact-v1 identity with the existing release key.
import { createHash, createPrivateKey, createPublicKey, sign } from 'node:crypto';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { basename, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

if (process.platform !== 'darwin') throw new Error('Client signing runs only on the Mac signing node');
const [metadataPath, archivePath, privatePath] = process.argv.slice(2);
if (!metadataPath || !archivePath || !privatePath || process.argv.length !== 5) {
  throw new Error('usage: sign-artifact.mjs <unsigned-artifact.json> <package> <existing-private-key.pem>');
}
const metadata = JSON.parse(readFileSync(metadataPath, 'utf8'));
const unsignedFields = ['schemaVersion', 'product', 'version', 'distributionKind', 'targetOs', 'targetArch',
  'packageFormat', 'fileName', 'contentType', 'sizeBytes', 'sha256'];
if (metadata.schemaVersion !== 'primerouter-artifact-manifest-v1' ||
    Object.keys(metadata).length !== unsignedFields.length ||
    unsignedFields.some(field => metadata[field] === undefined)) {
  throw new Error('Expected the current unsigned artifact manifest');
}
const key = createPrivateKey(readFileSync(privatePath));
if (key.asymmetricKeyType !== 'ed25519') throw new Error('Client signing requires the existing Ed25519 key');
const publicBytes = createPublicKey(key).export({type: 'spki', format: 'der'}).subarray(-32);
const workspace = fileURLToPath(new URL('../../', import.meta.url));
const pinned = Buffer.from(readFileSync(resolve(workspace, 'resources/client-release-signing-public.b64'), 'utf8').trim(), 'base64');
if (!pinned.equals(publicBytes)) throw new Error('Signing key does not match the pinned Client release key');
const bytes = readFileSync(archivePath);
if (metadata.fileName !== basename(archivePath) || bytes.length !== metadata.sizeBytes || createHash('sha256').update(bytes).digest('hex') !== metadata.sha256) {
  throw new Error('Artifact bytes do not match unsigned metadata');
}
const fields = ['product','version','distributionKind','targetOs','targetArch','sha256','sizeBytes'];
const payload = Buffer.from('primerouter-artifact-v1\n' + fields.map(field => metadata[field]).join('\n') + '\n');
metadata.signatureB64 = sign(null, payload, key).toString('base64');
const sidecar = archivePath + '.artifact.json';
if (existsSync(sidecar)) {
  const previous = JSON.parse(readFileSync(sidecar, 'utf8'));
  const keys = Object.keys(metadata).sort();
  if (JSON.stringify(Object.keys(previous).sort()) !== JSON.stringify(keys) ||
      keys.some(field => previous[field] !== metadata[field])) {
    throw new Error('Existing release artifact differs');
  }
}
writeFileSync(metadataPath, JSON.stringify(metadata, null, 2) + '\n');
