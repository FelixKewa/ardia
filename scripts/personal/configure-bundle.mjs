import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join, isAbsolute } from 'node:path';
import { installedKind, macApp } from './release-policy.mjs';

const [app, buildNumber] = process.argv.slice(2);
if (!app || !isAbsolute(app) || !/^[1-9][0-9]{3,}$/.test(buildNumber)) throw new Error('Usage: configure-bundle.mjs <absolute app path> <build number>');
const config = JSON.parse(readFileSync(new URL('./release-config.json', import.meta.url), 'utf8'));
const plist = join(app, 'Contents/Info.plist');
const read = () => JSON.parse(execFileSync('plutil', ['-convert', 'json', '-o', '-', plist], { encoding: 'utf8' }));
const before = read();
if (before.CFBundleIdentifier !== config.bundleIdentifier) throw new Error('Unexpected app identity.');
if (installedKind(before) !== macApp) throw new Error('Only the GPUI app can become a personal build.');
const version = before.CFBundleShortVersionString.replace(/-nightly\.\d+$/, '');
const values = {
  ACPersonalBuild: true,
  ACPersonalSigningCertificateSHA256: config.certificateSHA256,
  ACUpdateChannel: config.channel,
  ACReleaseNotesURL: `https://github.com/${config.repository}/releases/tag/personal-${buildNumber}`,
  SUFeedURL: config.feedURL,
  SUPublicEDKey: config.updatePublicKey,
  SUVerifyUpdateBeforeExtraction: true,
  SURequireSignedFeed: true,
  SUSignedFeedFailureExpirationInterval: 0,
  SUDefaultsDomain: 'com.ardia.browser.personal.updates',
  SUEnableAutomaticChecks: true,
  CFBundleVersion: buildNumber,
  CFBundleShortVersionString: `${version}-nightly.${buildNumber}`,
};
for (const [key, value] of Object.entries(values)) {
  const kind = typeof value === 'boolean' ? '-bool' : typeof value === 'number' ? '-integer' : '-string';
  execFileSync('plutil', ['-replace', key, kind, String(value), plist]);
}
const after = read();
const written = JSON.stringify(after);
const official = [before.SUFeedURL, before.SUPublicEDKey].filter(value => value && value !== config.feedURL && value !== config.updatePublicKey);
if (after.SUFeedURL !== config.feedURL || after.SUPublicEDKey !== config.updatePublicKey || official.some(value => written.includes(JSON.stringify(value).slice(1, -1)))) {
  throw new Error('The official update feed or key survived in the personal build.');
}
console.log(`Configured personal build ${buildNumber}.`);
