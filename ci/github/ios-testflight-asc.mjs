#!/usr/bin/env node
// App Store Connect for the TestFlight workflows (docs/release/MOBILE-CANDIDATES.md, "TestFlight").
//
//   preflight   reads the app, the certificate and the public testers' state; changes nothing
//   uploaded    prints true when App Store Connect has the build APP_VERSION (BUILD_NUMBER), else false and, right after
//               it, the id of a build that Apple refused under this number
//   post        brings that build to the internal group and to the external group behind PUBLIC_LINK; it waits while
//               REFUSED_BUILD_ID is all there is
//
// Every step looks at Apple's state first, so a run can be repeated.
import { createPrivateKey, sign } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { setTimeout as sleep } from 'node:timers/promises';

const required = (name, fallback) => {
  const value = process.env[name] ?? fallback;
  if (value === undefined || value === '') throw new Error(`${name} is not set`);
  return value;
};
const mode = process.argv[2];
if (!['preflight', 'uploaded', 'post'].includes(mode)) {
  console.error('usage: ios-testflight-asc.mjs preflight|uploaded|post');
  process.exit(2);
}

// The tests' stand-in; the token never goes to any other host.
const API = process.env.ASC_TEST_PORT
  ? `http://127.0.0.1:${Number(process.env.ASC_TEST_PORT)}`
  : 'https://api.appstoreconnect.apple.com';
const pollMs = Number(process.env.ASC_POLL_SECONDS ?? 30) * 1000;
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
  constructor(message, status, codes, detail) {
    super(message);
    this.status = status;
    this.codes = codes;
    this.detail = detail;
  }
}
// What Apple said about a read that may fail, on one line. The log is public: no address and no denylisted name.
const reason = (error) => {
  const text = [error.status ?? error.name, error.codes?.join(', '), error.detail].filter(Boolean).join(': ')
    .replace(/\S+@\S+/g, '(address withheld)').replace(/[\s`]+/g, ' ');
  return denied(text) ? `${error.status}: the reason contains a denylisted name` : text.slice(0, 300);
};
async function request(method, path, body) {
  const response = await fetch(`${API}${path}`, {
    method,
    headers: { Authorization: `Bearer ${token()}`, 'Content-Type': 'application/json' },
    body: body ? JSON.stringify(body) : undefined,
    signal: AbortSignal.timeout(60_000),
  });
  const text = await response.text();
  if (!response.ok) {
    let errors = [];
    try {
      errors = JSON.parse(text).errors ?? [];
    } catch {
      // Apple can return a non-JSON error body.
    }
    const detail = errors.map((error) => `${error.title}: ${error.detail}`).join('; ');
    // The reasons themselves: an error with associated errors only wraps them.
    const codes = errors.flatMap((error) => {
      const inner = Object.values(error.meta?.associatedErrors ?? {}).flat();
      return (inner.length > 0 ? inner : [error]).map((reason) => String(reason.code));
    });
    throw new ApiError(`${method} ${path.split('?')[0]} -> ${response.status} ${detail}`.trim(), response.status, codes, detail);
  }
  return text ? JSON.parse(text) : {};
}
const unclear = (error) => [500, 502, 503, 504].includes(error.status) || ['TimeoutError', 'AbortError', 'TypeError'].includes(error.name);
const transient = (error) => error.status === 429 || unclear(error);
// `once`: a request that must not run twice is repeated only when Apple says it did not take it (429).
async function api(method, path, body, { once = false } = {}) {
  for (let attempt = 1; ; attempt += 1) {
    try {
      return await request(method, path, body);
    } catch (error) {
      if (attempt === 5 || !transient(error) || (once && unclear(error))) throw error;
      console.error(`${method} ${path.split('?')[0]}: ${error.status ?? error.name}, trying again`);
      await sleep(pollMs * 2 ** (attempt - 1));
    }
  }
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
  output('### Public testers (read-only)');
  try {
    const group = await publicGroup(app.id);
    field('Group behind the public link', group ? `found, link ${group.attributes.publicLinkEnabled ? 'on' : 'off'}` : 'not found');
    await listBuilds('In review', app.id, IN_REVIEW);
    if (group) {
      await listUsage(await listBuilds('In the group', app.id, `&filter[betaGroups]=${group.id}`));
      await listPublicUse(group);
    }
  } catch (error) {
    field('State', `not readable (${reason(error)})`);
  }
}

const IN_REVIEW = '&filter[betaAppReviewSubmission.betaReviewState]=WAITING_FOR_REVIEW,IN_REVIEW&filter[expired]=false';
const ofVersion = (version) => `&filter[preReleaseVersion.version]=${encodeURIComponent(version)}`;
// Newest upload first; each build carries its version.
async function builds(appId, filters, limit = 200) {
  const result = await api('GET', `/v1/builds?filter[app]=${appId}&filter[preReleaseVersion.platform]=IOS${filters}` +
    `&include=preReleaseVersion,buildBetaDetail&sort=-uploadedDate&limit=${limit}`);
  const related = (build, name) => {
    const id = build.relationships?.[name]?.data?.id;
    return result.included?.find((item) => item.id === id && item.type === build.relationships[name].data.type)?.attributes;
  };
  return (result.data ?? []).map((build) => ({
    ...build,
    marketing: related(build, 'preReleaseVersion')?.version,
    external: related(build, 'buildBetaDetail')?.externalBuildState,
  }));
}
const accepted = (build) => ['PROCESSING', 'VALID'].includes(build.attributes.processingState);
const usable = (build) => accepted(build) && !build.attributes.expired;
const newestFirst = (a, b) => Number(b.attributes.version) - Number(a.attributes.version);
async function listBuilds(label, appId, filters) {
  const found = await builds(appId, filters, 5);
  field(label, found.map((build) => `${build.marketing} (${build.attributes.version}): ${build.external}`).join(', ') || 'no build');
  return found;
}
// The counts below are only information, and an upload comes after them. So each is asked for once, and none fails the run.
const count = (label, value) => output(`- ${label}: \`${denied(value) ? 'contains a denylisted name (value withheld)' : value}\``);
const total = (items, name) => items.flatMap((item) => item.dataPoints ?? []).reduce((all, point) => all + (point.values?.[name] ?? 0), 0);
// Counts only, of the internal and the public testers together: nothing here says who they are.
async function listUsage(found) {
  const counts = [];
  for (const build of found) {
    try {
      // Apple refuses `limit` here, because these numbers can't be grouped or filtered.
      const { data } = await request('GET', `/v1/builds/${build.id}/metrics/betaBuildUsages`);
      counts.push(`${build.attributes.version}: ${total(data ?? [], 'installCount')} installs, ${total(data ?? [], 'sessionCount')} sessions`);
    } catch (error) {
      counts.push(`${build.attributes.version}: not readable (${reason(error)})`);
    }
  }
  count('Used, internal testers included', counts.join('; ') || 'no build');
}
// Counts only, of the testers behind the public link. It asks for no name or address.
async function listPublicUse(group) {
  const read = async (label, get) => count(label, await get().catch((error) => `not readable (${reason(error)})`));
  await read('Public testers so far', async () => {
    const { data, links } = await request('GET', `/v1/betaGroups/${group.id}/betaTesters?fields[betaTesters]=state,appDevices&limit=200`);
    const installed = data.filter((tester) => tester.attributes.state === 'INSTALLED');
    const kinds = new Map();
    for (const { attributes } of installed) {
      // A model is "iPhone14_7": only the kind of device is printed.
      for (const device of attributes.appDevices?.length ? attributes.appDevices : [undefined]) {
        const kind = device ? `${device.model?.match(/^[A-Za-z]+/)?.[0] ?? 'unknown device'} with ${device.appBuildVersion ?? 'an unknown build'}` : 'no device given';
        kinds.set(kind, (kinds.get(kind) ?? 0) + 1);
      }
    }
    const devices = [...kinds].sort(([a], [b]) => b.localeCompare(a)).map(([kind, times]) => `${kind}: ${times}`).join(', ');
    return `${links?.next ? 'of the first ' : ''}${data.length} testers, ${installed.length} installed it; devices: ${devices || 'none'}`;
  });
  await read('Public testers in the last 90 days', async () => {
    // Apple refuses this one without a group, though its specification doesn't say so. One item is one tester.
    const { data, links } = await request('GET', `/v1/betaGroups/${group.id}/metrics/betaTesterUsages?groupBy=betaTesters&period=P90D&limit=200`);
    if (!data.some((tester) => tester.dataPoints?.length)) return 'Apple gave no numbers';
    const opened = data.filter((tester) => total([tester], 'sessionCount') > 0);
    return `${links?.next ? 'of the first 200: ' : ''}${opened.length} testers opened it, ${total(data, 'sessionCount')} sessions, ${total(data, 'crashCount')} crashes`;
  });
}

const findBuild = async (appId, version, buildNumber) =>
  (await builds(appId, `${ofVersion(version)}&filter[version]=${encodeURIComponent(buildNumber)}`, 1))[0];

async function waitForBuild(appId, version, buildNumber) {
  const deadline = Date.now() + Number(process.env.PROCESSING_TIMEOUT_MINUTES || 45) * 60_000;
  for (;;) {
    const found = await findBuild(appId, version, buildNumber);
    const build = found?.id === process.env.REFUSED_BUILD_ID ? undefined : found;
    const state = build?.attributes.processingState;
    console.error(`build ${version} (${buildNumber}): ${state ?? 'not visible yet'}`);
    if (build && state !== 'PROCESSING') return build;
    if (Date.now() > deadline) throw new Error(`Build ${version} (${buildNumber}) still ${state ?? 'missing'} after the timeout`);
    await sleep(pollMs);
  }
}

// A build Apple refused (INVALID, FAILED) does not count: its number can be uploaded again. An expired one does.
async function uploaded() {
  const app = await findApp();
  const deadline = Date.now() + Number(process.env.WAIT_MINUTES || 0) * 60_000;
  for (;;) {
    const build = await findBuild(app.id, required('APP_VERSION'), required('BUILD_NUMBER'));
    if (build && accepted(build)) return 'true';
    if (Date.now() >= deadline) return `false${build?.id ?? ''}`;
    await sleep(pollMs);
  }
}

const complianceSteps = [
  'Open App Store Connect, select the app, open TestFlight, select this build, and choose Manage under Missing Compliance.',
  'Answer Yes to Does your app use encryption?',
  'Answer No to proprietary or non-standard algorithms because the app uses standard third-party algorithms.',
  'Choose whether the app is available on the French App Store according to the owner\'s export-compliance decision.',
];
async function exportCompliance(build) {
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
}

// What testers read: the release notes' highlights, without the ones about desktop systems and installers.
function releaseNotes(version) {
  let text = '';
  try {
    text = readFileSync(new URL(`../../docs/release/${version}-notes.md`, import.meta.url), 'utf8');
  } catch (error) {
    if (error.code !== 'ENOENT') throw error;
  }
  const highlights = text.replace(/<!--[\s\S]*?-->/g, '').split(/^## /m).find((part) => /^Highlights\s*$/m.test(part.split('\n')[0])) ?? '';
  const items = highlights.split('\n')
    .filter((line) => line.startsWith('- ') && !/\b(?:Windows|macOS|Mac|Linux|Flatpak|AppImage|installer|desktop)\b/i.test(line))
    .map((line) => `• ${line.slice(2).replace(/\[([^\]]+)\]\([^)]*\)/g, '$1').replace(/\s*\(#\d+\)/g, '').replace(/\*\*|`/g, '').trim()}`);
  while (items.join('\n').length > 3000) items.pop();
  return items.length > 0
    ? `New in ${version}:\n${items.join('\n')}`
    : `Version ${version} has fixes and improvements. Use the app as you normally would, and tell us in TestFlight if something looks wrong.`;
}
async function setNotes(build, version) {
  const given = process.env.WHAT_TO_TEST;
  const existing = await api('GET', `/v1/builds/${build.id}/betaBuildLocalizations`);
  const localization = existing.data?.find((item) => item.attributes.locale === 'en-US');
  if (!given && process.env.KEEP_NOTES === 'true' && localization?.attributes.whatsNew) {
    field('What to Test', 'already set (en-US)');
    return;
  }
  const whatsNew = given || releaseNotes(version);
  if (denied(whatsNew)) throw new Error('What to Test contains a denylisted name (value withheld)');
  if (localization) {
    await api('PATCH', `/v1/betaBuildLocalizations/${localization.id}`, {
      data: { type: 'betaBuildLocalizations', id: localization.id, attributes: { whatsNew } },
    });
  } else {
    await api('POST', '/v1/betaBuildLocalizations', {
      data: {
        type: 'betaBuildLocalizations',
        attributes: { locale: 'en-US', whatsNew },
        relationships: { build: { data: { type: 'builds', id: build.id } } },
      },
    }, { once: true });
  }
  field('What to Test', 'set (en-US)');
}

const betaDetail = async (build) => (await api('GET', `/v1/builds/${build.id}/buildBetaDetail`)).data;
async function addToGroup(appId, group, build) {
  if ((await builds(appId, `&filter[betaGroups]=${group.id}&filter[id]=${build.id}`, 1)).length > 0) return;
  await api('POST', `/v1/betaGroups/${group.id}/relationships/builds`, { data: [{ type: 'builds', id: build.id }] });
}

async function internalTesters(app, build) {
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
    }, { once: true })).data;
  }
  const state = (await betaDetail(build))?.attributes.internalBuildState;
  if (['MISSING_EXPORT_COMPLIANCE', 'IN_EXPORT_COMPLIANCE_REVIEW'].includes(state)) {
    throw new Error(`the build is uploaded but nobody can test it yet: ${state}. Finish it in App Store Connect; do not upload it again`);
  }
  if (!group.attributes.hasAccessToAllBuilds) await addToGroup(app.id, group, build);
  field('Internal group', `${groupName}: has the build`);
}

// Read only: this script never creates an external group and never changes its link, limit or testers.
async function publicGroup(appId) {
  const code = new URL(required('PUBLIC_LINK')).pathname.split('/').pop();
  const groups = await api('GET', `/v1/betaGroups?filter[app]=${appId}&filter[isInternalGroup]=false&limit=200`);
  return groups.data?.find((item) => !item.attributes.isInternalGroup && item.attributes.publicLink?.split('/').pop() === code);
}

const WAITING = ['WAITING_FOR_BETA_REVIEW', 'IN_BETA_REVIEW'];
const APPROVED = ['BETA_APPROVED', 'READY_FOR_BETA_TESTING', 'IN_BETA_TESTING'];
// Apple moves a build on by itself a moment after a change; gives the last state after a few looks.
async function settle(build, done) {
  for (let look = 1; ; look += 1) {
    const state = (await betaDetail(build))?.attributes.externalBuildState;
    if (done(state) || look === 6) return state;
    await sleep(pollMs);
  }
}

async function isExpired(appId, build) {
  try {
    return (await builds(appId, `&filter[id]=${build.id}`, 1))[0]?.attributes.expired;
  } catch {
    return undefined;
  }
}
// True once the build is expired, false when it left the review without that, undefined when nobody can tell.
async function expireInReview(appId, build) {
  for (let attempt = 1; ; attempt += 1) {
    // Before every request: Apple may be done with it by now.
    const state = (await betaDetail(build))?.attributes.externalBuildState;
    if (!WAITING.includes(state)) return state === 'EXPIRED' || isExpired(appId, build);
    try {
      await request('PATCH', `/v1/builds/${build.id}`, { data: { type: 'builds', id: build.id, attributes: { expired: true } } });
      return true;
    } catch (error) {
      // An error can come after Apple did it.
      if ((await isExpired(appId, build)) === true) return true;
      if (!transient(error) || attempt === 5) throw error;
      await sleep(pollMs * 2 ** (attempt - 1));
    }
  }
}
// Testers get the newest build, and Apple reviews one build of a version at a time. So an older build of the version that is
// still in review makes way, once Apple refuses the newer one because of it. Expiring is the only way out of the review and
// can't be undone; the internal testers lose the build too, and have the newer one by now. Apple can approve the build at any
// moment, so it leaves the external groups first, and is expired only if it is still in review a while later: public testers
// didn't have it before, and an approval from then on no longer gives it to them.
async function withdraw(app, older, build, version) {
  const name = `build ${older.attributes.version} of ${older.marketing}`;
  if (older.marketing !== version || !(Number(older.attributes.version) < Number(build.attributes.version))) {
    throw new Error(`Apple is still reviewing ${name}, which is not an older build of ${version}, so it stays. The internal group has this build`);
  }
  // The list can be a moment old. A build that is approved by now stays where it is.
  if (!WAITING.includes((await betaDetail(older))?.attributes.externalBuildState)) return false;
  const groups = (await api('GET', `/v1/betaGroups?filter[app]=${app.id}&filter[builds]=${older.id}&filter[isInternalGroup]=false&limit=200`))
    .data.map(({ id }) => ({ type: 'betaGroups', id }));
  const inGroups = async (method) => groups.length > 0 && api(method, `/v1/builds/${older.id}/relationships/betaGroups`, { data: groups });
  let expired;
  let problem;
  try {
    // For whoever finds this run stopped halfway.
    console.error(`${name} leaves its external groups for the withdrawal: ${groups.map(({ id }) => id).join(', ') || 'none'}`);
    await inGroups('DELETE');
    await sleep(pollMs);
    expired = await expireInReview(app.id, older);
  } catch (error) {
    problem = error;
    expired = await isExpired(app.id, older);
  }
  if (expired) {
    console.error(`withdrawn: ${name}`);
    field('Withdrawn', `${name}, which was still in Apple's review`);
    return true;
  }
  let back = '';
  try {
    await inGroups('POST');
  } catch (error) {
    back = ` Putting it back into its external groups failed: ${error.message}. Check them in App Store Connect.`;
  }
  if (expired === false && !problem && !back) {
    field('Not withdrawn', `${name}: Apple was done with it in the meantime, and it is back in its groups`);
    return false;
  }
  throw new Error(`the withdrawal of ${name} from Apple's review did not go through${problem ? `: ${problem.message}` : ''}. ` +
    `${expired === false ? 'It is not expired' : 'Whether it is expired after all is unknown'}.${back} The internal group has this build`);
}

async function submitForReview(app, build, version) {
  const withdrawn = new Set();
  for (let look = 1; ; look += 1) {
    try {
      await api('POST', '/v1/betaAppReviewSubmissions', {
        data: { type: 'betaAppReviewSubmissions', relationships: { build: { data: { type: 'builds', id: build.id } } } },
      });
      return;
    } catch (error) {
      if (![409, 422].includes(error.status)) throw error;
      // Only when that is the one reason: with another one, a withdrawal would not help.
      if (error.codes.length === 0 || !error.codes.every((code) => code.endsWith('ANOTHER_BUILD_IN_REVIEW'))) {
        const state = await settle(build, (now) => now !== 'READY_FOR_BETA_SUBMISSION');
        if (![...WAITING, ...APPROVED].includes(state)) throw error;
        return;
      }
      if (look === 6) throw error;
    }
    const other = (await builds(app.id, ofVersion(version) + IN_REVIEW)).find((item) => item.id !== build.id && !withdrawn.has(item.id));
    if (other && (await withdraw(app, other, build, version))) withdrawn.add(other.id);
    // A build leaves the review a moment later.
    await sleep(pollMs);
  }
}

async function publicTesters(app, build, version) {
  const group = await publicGroup(app.id);
  if (!group) throw new Error('no external group has the public link; the internal group has the build');
  if (!group.attributes.publicLinkEnabled) throw new Error('the public link is switched off; the internal group has the build');
  const newer = (await builds(app.id, ofVersion(version)))
    .filter((item) => usable(item) && Number(item.attributes.version) > Number(build.attributes.version)).sort(newestFirst)[0];
  if (newer) {
    field('Public testers', `get the newer build ${newer.attributes.version} of this version instead`);
    return;
  }
  const detail = await betaDetail(build);
  if (detail.attributes.autoNotifyEnabled !== true) {
    await api('PATCH', `/v1/buildBetaDetails/${detail.id}`, {
      data: { type: 'buildBetaDetails', id: detail.id, attributes: { autoNotifyEnabled: true } },
    });
  }
  let state = await settle(build, (now) => now !== 'PROCESSING');
  if (state === 'READY_FOR_BETA_SUBMISSION') {
    await submitForReview(app, build, version);
    state = await settle(build, (now) => now !== 'READY_FOR_BETA_SUBMISSION');
  }
  if (![...WAITING, ...APPROVED].includes(state)) {
    throw new Error(`the public testers cannot get this build: Apple says ${state}. See the build in App Store Connect, TestFlight`);
  }
  await addToGroup(app.id, group, build);
  if (APPROVED.includes(state)) {
    state = await settle(build, (now) => now === 'IN_BETA_TESTING');
    // Approved, but not started: nobody has the build yet, and Apple starts the test on this request.
    if (state !== 'IN_BETA_TESTING') {
      try {
        await api('POST', '/v1/buildBetaNotifications', {
          data: { type: 'buildBetaNotifications', relationships: { build: { data: { type: 'builds', id: build.id } } } },
        }, { once: true });
      } catch (error) {
        if (![409, 422].includes(error.status)) throw error;
      }
      state = await settle(build, (now) => now === 'IN_BETA_TESTING');
    }
  }
  if (state === 'IN_BETA_TESTING') field('Public testers', 'testers have it');
  else if (WAITING.includes(state)) field('Public testers', "waiting for Apple's review; testers get it once Apple approves it");
  else throw new Error(`Apple approved the build but did not start the test (${state}). In App Store Connect, TestFlight, open the build and click Notify Testers`);
}

async function finish(app, build, version) {
  output('### TestFlight');
  field('App', app.attributes.name);
  field('Version', version);
  field('Build number', build.attributes.version);
  field('Processing state', build.attributes.processingState);
  if (build.attributes.processingState !== 'VALID') throw new Error(`the build finished processing as ${build.attributes.processingState}`);
  if (build.attributes.expired) throw new Error('the build has expired, and Apple takes its number only once: testers need the build of a new release tag');
  await exportCompliance(build);
  try {
    await setNotes(build, version);
  } catch (error) {
    fail(`What to Test: ${error.message}`);
  }
  await internalTesters(app, build);
  await publicTesters(app, build, version);
}
async function post() {
  const version = required('APP_VERSION');
  const buildNumber = required('BUILD_NUMBER');
  if (!/^\d+\.\d+\.\d+$/.test(version) || !/^\d+$/.test(buildNumber)) throw new Error('the version must be X.Y.Z and the build number digits');
  const app = await findApp();
  await finish(app, await waitForBuild(app.id, version, buildNumber), version);
}

try {
  if (mode === 'uploaded') output(await uploaded());
  else await { preflight, post }[mode]();
} catch (error) {
  fail(error.message);
  // Its caller keeps stdout, so the reason has to reach the log another way.
  if (mode === 'uploaded') console.error(`::error::${lines.at(-1)}`);
}
if (mode !== 'uploaded') output(`- Denylist: ${denylist.length} names checked`);
console.log(lines.join('\n'));
process.exitCode = failed ? 1 : 0;
