#!/usr/bin/env node
// App Store Connect checks and post-upload bookkeeping for the manual iOS TestFlight workflow.
import { createPrivateKey, sign } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { setTimeout as sleep } from 'node:timers/promises';

const required = (name, fallback) => {
  const value = process.env[name] ?? fallback;
  if (value === undefined || value === '') throw new Error(`${name} is not set`);
  return value;
};
const mode = process.argv[2];
if (!['preflight', 'post'].includes(mode)) {
  console.error('usage: ios-testflight-asc.mjs preflight|post');
  process.exit(2);
}

const API = 'https://api.appstoreconnect.apple.com';
const key = createPrivateKey(readFileSync(required('ASC_KEY_PATH')));
const keyId = required('ASC_KEY_ID');
const issuer = required('ASC_ISSUER_ID');
const bundleId = required('BUNDLE_ID');
const denylist = (process.env.SIGNING_NAME_DENYLIST ?? '')
  .split(',')
  .map((name) => name.trim().toLowerCase())
  .filter(Boolean);
const denied = (value) => denylist.some((name) => String(value ?? '').toLowerCase().includes(name));
const lines = [];
let failed = false;
const output = (line = '') => lines.push(line);
const fail = (message) => {
  failed = true;
  output(`- **FAILED:** ${denied(message) ? 'a denylisted name was found (value withheld)' : message}`);
};
const field = (label, value) => {
  if (denied(value)) fail(`${label} contains a denylisted name (value withheld)`);
  else output(`- ${label}: \`${value ?? 'n/a'}\``);
};
const b64url = (data) => Buffer.from(data).toString('base64url');
const token = () => {
  const now = Math.floor(Date.now() / 1000);
  const header = b64url(JSON.stringify({ alg: 'ES256', kid: keyId, typ: 'JWT' }));
  const body = b64url(JSON.stringify({ iss: issuer, iat: now, exp: now + 600, aud: 'appstoreconnect-v1' }));
  const signature = sign('sha256', Buffer.from(`${header}.${body}`), { key, dsaEncoding: 'ieee-p1363' });
  return `${header}.${body}.${b64url(signature)}`;
};

class ApiError extends Error {
  constructor(message, status) {
    super(message);
    this.status = status;
  }
}
async function api(method, path, body) {
  const response = await fetch(`${API}${path}`, {
    method,
    headers: { Authorization: `Bearer ${token()}`, 'Content-Type': 'application/json' },
    body: body ? JSON.stringify(body) : undefined,
    signal: AbortSignal.timeout(60_000),
  });
  const text = await response.text();
  if (!response.ok) {
    let detail = '';
    try {
      detail = JSON.parse(text).errors?.map((error) => `${error.title}: ${error.detail}`).join('; ') ?? '';
    } catch {
      // Apple can return a non-JSON error body.
    }
    throw new ApiError(`${method} ${path.split('?')[0]} -> ${response.status} ${detail}`.trim(), response.status);
  }
  return text ? JSON.parse(text) : {};
}

async function findApp() {
  const result = await api('GET', `/v1/apps?filter[bundleId]=${encodeURIComponent(bundleId)}&fields[apps]=name,bundleId,sku`);
  const app = result.data?.find((item) => item.attributes.bundleId === bundleId);
  if (!app) throw new Error(`No App Store Connect app with bundle id ${bundleId}`);
  return app;
}

async function preflight() {
  const app = await findApp();
  output('### App Store Connect preflight (read-only)');
  field('App', app.attributes.name);
  field('Bundle id', app.attributes.bundleId);
  field('SKU', app.attributes.sku);
  try {
    const ids = await api('GET', `/v1/bundleIds?filter[identifier]=${encodeURIComponent(bundleId)}&fields[bundleIds]=identifier,name,seedId`);
    const record = ids.data?.find((item) => item.attributes.identifier === bundleId);
    field('Bundle id record', record ? `${record.attributes.name} (team prefix ${record.attributes.seedId})` : 'not found');
  } catch (error) {
    if (error.status !== 403) throw error;
    field('Bundle id record', 'not readable with this key');
  }
  if (process.env.CERT_SERIAL) {
    try {
      const certs = await api('GET', `/v1/certificates?filter[serialNumber]=${encodeURIComponent(process.env.CERT_SERIAL)}&fields[certificates]=name,displayName,certificateType`);
      const cert = certs.data?.[0];
      field('Certificate', cert ? `${cert.attributes.name} - ${cert.attributes.displayName} (${cert.attributes.certificateType})` : 'not found');
    } catch (error) {
      if (error.status !== 403) throw error;
      field('Certificate', 'not readable with this key');
    }
  }
}

async function waitForBuild(appId, version, buildNumber) {
  const query = `/v1/builds?filter[app]=${appId}&filter[version]=${encodeURIComponent(buildNumber)}` +
    `&filter[preReleaseVersion.version]=${encodeURIComponent(version)}&filter[preReleaseVersion.platform]=IOS&limit=1`;
  const timeout = Number(required('PROCESSING_TIMEOUT_MINUTES', '45')) * 60_000;
  const deadline = Date.now() + timeout;
  for (;;) {
    let build;
    try {
      build = (await api('GET', query)).data?.[0];
    } catch (error) {
      const transient = [429, 500, 502, 503, 504].includes(error.status) || ['TimeoutError', 'AbortError', 'TypeError'].includes(error.name);
      if (!transient || Date.now() > deadline) throw error;
      await sleep(30_000);
      continue;
    }
    const state = build?.attributes.processingState;
    console.error(`build ${version} (${buildNumber}): ${state ?? 'not visible yet'}`);
    if (build && state !== 'PROCESSING') return build;
    if (Date.now() > deadline) throw new Error(`Build ${version} (${buildNumber}) still ${state ?? 'missing'} after the timeout`);
    await sleep(30_000);
  }
}

const complianceSteps = [
  'Open App Store Connect, select the app, open TestFlight, select this build, and choose Manage under Missing Compliance.',
  'Answer Yes to Does your app use encryption?',
  'Answer No to proprietary or non-standard algorithms because the app uses standard third-party algorithms.',
  'Choose whether the app is available on the French App Store according to the owner\'s export-compliance decision.',
];
async function exportCompliance(appId, build) {
  output('### Export compliance');
  if (build.attributes.usesNonExemptEncryption === false) {
    field('Info.plist', 'ITSAppUsesNonExemptEncryption = NO');
    return;
  }
  let current = null;
  try {
    current = (await api('GET', `/v1/builds/${build.id}/appEncryptionDeclaration`)).data ?? null;
  } catch (error) {
    if (error.status !== 404 && error.status !== 403) throw error;
  }
  if (current?.attributes?.appEncryptionDeclarationState === 'APPROVED') {
    field('Declaration', `${current.id} (APPROVED, already attached)`);
    return;
  }
  output('- The build needs an App Store Connect export-compliance answer.');
  for (const step of complianceSteps) output(`  1. ${step}`);
  // Do not create or attach a declaration automatically. The French-store answer belongs to the Apple Admin.
  void appId;
}

async function post() {
  const app = await findApp();
  const version = required('APP_VERSION');
  const buildNumber = required('BUILD_NUMBER');
  const build = await waitForBuild(app.id, version, buildNumber);
  output('### App Store Connect after upload');
  field('App', app.attributes.name);
  field('Build id', build.id);
  field('Version', version);
  field('Build number', build.attributes.version);
  field('Processing state', build.attributes.processingState);
  if (build.attributes.processingState !== 'VALID') {
    fail(`the build finished processing as ${build.attributes.processingState}`);
    return;
  }
  await exportCompliance(app.id, build);
  const text = process.env.WHAT_TO_TEST;
  if (text) {
    const existing = await api('GET', `/v1/builds/${build.id}/betaBuildLocalizations`);
    const localization = existing.data?.find((item) => item.attributes.locale === 'en-US');
    if (localization) {
      await api('PATCH', `/v1/betaBuildLocalizations/${localization.id}`, {
        data: { type: 'betaBuildLocalizations', id: localization.id, attributes: { whatsNew: text } },
      });
    } else {
      await api('POST', '/v1/betaBuildLocalizations', {
        data: {
          type: 'betaBuildLocalizations',
          attributes: { locale: 'en-US', whatsNew: text },
          relationships: { build: { data: { type: 'builds', id: build.id } } },
        },
      });
    }
    field('What to Test', 'set (en-US)');
  }
  const groupName = required('BETA_GROUP', 'DashPay Desktop Internal');
  const groups = await api('GET', `/v1/apps/${app.id}/betaGroups?limit=200`);
  let group = groups.data?.find((item) => item.attributes.name === groupName);
  if (group && !group.attributes.isInternalGroup) throw new Error(`Beta group ${groupName} exists but is external`);
  if (!group) {
    group = (await api('POST', '/v1/betaGroups', {
      data: {
        type: 'betaGroups',
        attributes: { name: groupName, isInternalGroup: true, hasAccessToAllBuilds: false },
        relationships: { app: { data: { type: 'apps', id: app.id } } },
      },
    })).data;
  }
  const detail = (await api('GET', `/v1/builds/${build.id}/buildBetaDetail`)).data?.attributes ?? {};
  if (['MISSING_EXPORT_COMPLIANCE', 'IN_EXPORT_COMPLIANCE_REVIEW'].includes(detail.internalBuildState)) {
    fail(`the build is uploaded but ${groupName} cannot test it yet: ${detail.internalBuildState}. Finish it in App Store Connect; do not upload it again`);
    return;
  }
  if (group.attributes.hasAccessToAllBuilds) {
    field('Internal group', `${groupName} (gets every build)`);
    return;
  }
  await api('POST', `/v1/betaGroups/${group.id}/relationships/builds`, { data: [{ type: 'builds', id: build.id }] });
  field('Internal group', groupName);
  field('Build in group', 'yes');
}

try {
  await (mode === 'preflight' ? preflight : post)();
} catch (error) {
  fail(denied(error.message) ? 'an App Store Connect error mentioned a denylisted name (value withheld)' : error.message);
}
output(`- Denylist: ${denylist.length} names checked`);
console.log(lines.join('\n'));
process.exitCode = failed ? 1 : 0;
