// `pnpm release [--publish --notes <file>]`: checks, tests, signed build and latest.json for the version in the
// manifests. Without --publish it stops there and prints what publishing would do. With --publish (after a y/N
// prompt): tag v<version>, push main + the tag, create the GitHub release with the setup .exe and latest.json, then
// confirm the updater URL serves the new version. The signing key is passed to the build by path in the environment
// only; it is never printed.
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync, statSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline/promises';

const ROOT = join(import.meta.dirname, '..');
const REPO = 'Alxtoo/toolbelt';
const args = process.argv.slice(2);
const publish = args.includes('--publish');
const notesAt = args.indexOf('--notes');
const notes = notesAt >= 0 && args[notesAt + 1] ? resolve(args[notesAt + 1]) : null;

const fail = (msg) => {
  console.error(`release: ${msg}`);
  process.exit(1);
};
const step = (msg) => console.log(`\n== ${msg}`);

/** Runs a command, output shown; stops the release on failure. */
function run(cmd, a, opts = {}) {
  // pnpm is a .cmd shim, which only a shell runs: its arguments here are fixed words without spaces.
  const r = cmd === 'pnpm' ? spawnSync(`pnpm ${a.join(' ')}`, { cwd: ROOT, stdio: 'inherit', shell: true, ...opts }) : spawnSync(cmd, a, { cwd: ROOT, stdio: 'inherit', ...opts });
  if (r.status !== 0) fail(`\`${cmd} ${a.join(' ')}\` failed`);
}
/** A command's trimmed stdout ('' on failure). */
const out = (cmd, a) => (spawnSync(cmd, a, { cwd: ROOT, encoding: 'utf8' }).stdout ?? '').trim();

// ---------- checks before anything runs ----------

if (args.some((a, i) => !['--publish', '--notes'].includes(a) && args[i - 1] !== '--notes')) fail(`unknown argument; usage: pnpm release [--publish --notes <file>]`);
if (out('git', ['status', '--porcelain'])) fail('the working tree has uncommitted changes');
const branch = out('git', ['rev-parse', '--abbrev-ref', 'HEAD']);
if (branch !== 'main') fail(`releases are made from main, not "${branch}"`);

const json = (p) => JSON.parse(readFileSync(join(ROOT, p), 'utf8'));
const versions = {
  'package.json': json('package.json').version,
  'src-tauri/tauri.conf.json': json('src-tauri/tauri.conf.json').version,
  // The first `version =` is [package]'s (it comes before any dependency table).
  'src-tauri/Cargo.toml': readFileSync(join(ROOT, 'src-tauri', 'Cargo.toml'), 'utf8').match(/^version\s*=\s*"([^"]+)"/m)?.[1],
};
const version = versions['src-tauri/tauri.conf.json'];
if (!version || Object.values(versions).some((v) => v !== version)) fail(`versions differ: ${JSON.stringify(versions)}`);
const tag = `v${version}`;
if (out('git', ['tag', '--list', tag])) fail(`tag ${tag} already exists locally`);
if (out('git', ['ls-remote', '--tags', 'origin', `refs/tags/${tag}`])) fail(`tag ${tag} already exists on origin`);

const key = join(homedir(), '.tauri', 'toolbelt-updater.key');
if (!existsSync(key)) fail(`no signing key at ${key}`);
if (publish) {
  if (!notes || !existsSync(notes) || !statSync(notes).size) fail('--publish needs --notes <file> (a non-empty release notes file)');
  if (!process.stdin.isTTY) fail('--publish asks for confirmation: run it in a terminal');
  if (spawnSync('gh', ['auth', 'status'], { stdio: 'ignore' }).status !== 0) fail('gh is not installed or not logged in');
}
console.log(`Toolbelt ${version} from main @ ${out('git', ['rev-parse', '--short', 'HEAD'])}`);

// ---------- tests, build, manifest ----------

step('cargo test');
run('cargo', ['test'], { cwd: join(ROOT, 'src-tauri') });
step('pnpm test');
run('pnpm', ['test']);
step('pnpm check');
run('pnpm', ['check']);

step('signed build');
// Tauri 2 reads the key (its path or its contents) from TAURI_SIGNING_PRIVATE_KEY, not *_PATH. CARGO_TARGET_DIR is inherited.
run('pnpm', ['tauri', 'build'], { env: { ...process.env, TAURI_SIGNING_PRIVATE_KEY: key } });
step('latest.json');
run('node', [join(ROOT, 'scripts', 'release-manifest.mjs')]);

const dir = join(process.env.CARGO_TARGET_DIR ? resolve(process.env.CARGO_TARGET_DIR) : join(ROOT, 'src-tauri', 'target'), 'release', 'bundle', 'nsis');
const setup = join(dir, `Toolbelt_${version}_x64-setup.exe`);
const manifest = join(dir, 'latest.json');
if (!existsSync(setup) || JSON.parse(readFileSync(manifest, 'utf8')).version !== version) fail(`missing ${setup} or a latest.json for ${version}`);
// The tag must name exactly what was built and tested.
if (out('git', ['status', '--porcelain'])) fail('the build changed tracked files: commit them and run again');

const plan = [
  ['git', ['tag', '-a', tag, '-m', `Toolbelt ${version}`]],
  ['git', ['push', 'origin', 'main']],
  ['git', ['push', 'origin', tag]],
  ['gh', ['release', 'create', tag, '--repo', REPO, '--verify-tag', '--latest', '--title', `Toolbelt ${version}`, '--notes-file', notes ?? '<notes file>', setup, manifest]],
];
step(publish ? 'publishing' : 'dry run: built and checked, nothing published');
for (const [c, a] of plan) console.log(`  ${c} ${a.map((x) => (/\s/.test(x) ? `"${x}"` : x)).join(' ')}`);
const LATEST = `https://github.com/${REPO}/releases/latest/download/latest.json`;
console.log(`  then check ${LATEST} serves ${version}`);
if (!publish) {
  console.log('\nRun `pnpm release --publish --notes <file>` to do this.');
  process.exit(0);
}

const rl = createInterface({ input: process.stdin, output: process.stdout });
const answer = (await rl.question(`\nPublish Toolbelt ${version} (tag, push, GitHub release)? [y/N] `)).trim().toLowerCase();
rl.close();
if (answer !== 'y' && answer !== 'yes') fail('not published');
for (const [c, a] of plan) run(c, a);

step('checking the live update manifest');
for (let i = 0; i < 10; i++) {
  const live = await fetch(LATEST, { cache: 'no-store' }).then((r) => (r.ok ? r.json() : null)).catch(() => null);
  if (live?.version === version) {
    console.log(`${LATEST} serves ${version}. Released.`);
    process.exit(0);
  }
  await new Promise((r) => setTimeout(r, 6000));
}
fail(`released, but ${LATEST} doesn't serve ${version} yet: check the release page`);
