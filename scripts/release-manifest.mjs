// `pnpm release:manifest`: writes latest.json (the updater manifest) next to the NSIS installer that
// `pnpm tauri build` produced and signed. Upload both files, plus the setup .exe, to the GitHub release v<version>.
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const root = join(import.meta.dirname, '..');
const { version } = JSON.parse(readFileSync(join(root, 'src-tauri', 'tauri.conf.json'), 'utf8'));
const target = process.env.CARGO_TARGET_DIR || join(root, 'src-tauri', 'target');
const dir = join(target, 'release', 'bundle', 'nsis');
const setup = `Toolbelt_${version}_x64-setup.exe`;

let signature;
try {
  signature = readFileSync(join(dir, `${setup}.sig`), 'utf8').trim();
} catch {
  console.error(`No ${setup}.sig in ${dir}.\nRun \`pnpm tauri build\` with TAURI_SIGNING_PRIVATE_KEY (the key file's path or contents) set first.`);
  process.exit(1);
}

const manifest = {
  version,
  notes: `Toolbelt ${version}`,
  pub_date: new Date().toISOString(),
  platforms: {
    'windows-x86_64': { signature, url: `https://github.com/Alxtoo/toolbelt/releases/download/v${version}/${setup}` },
  },
};
const out = join(dir, 'latest.json');
writeFileSync(out, JSON.stringify(manifest, null, 2) + '\n');
console.log(`Wrote ${out}`);
