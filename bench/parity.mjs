// Starts the mock upstream, the Node server and the Rust server, sends the
// same requests to both servers and checks the responses match.
//   node bench/parity.mjs
import { spawn } from 'node:child_process';
import { isDeepStrictEqual } from 'node:util';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const exe = process.platform === 'win32' ? '.exe' : '';
const MOCK = 'http://127.0.0.1:4000';
const upstreamEnv = {
  ITUNES_BASE: MOCK, APPLE_MUSIC_BASE: MOCK, AMP_API_BASE: MOCK, GITHUB_API_BASE: MOCK,
};

const procs = [];
function start(cmd, args, env) {
  const p = spawn(cmd, args, { cwd: root, env: { ...process.env, ...env }, stdio: 'ignore' });
  procs.push(p);
  return p;
}
async function waitUp(url) {
  for (let i = 0; i < 100; i++) {
    try { await fetch(url); return; } catch { await new Promise((r) => setTimeout(r, 100)); }
  }
  throw new Error(`not up: ${url}`);
}

start(path.join(root, 'bench/mock-upstream/target/release/mock-upstream' + exe), [], { PORT: '4000' });
start(process.execPath, ['server.js'], { ...upstreamEnv, PORT: '3001' });
start(path.join(root, 'rust-server/target/release/artwork-server' + exe), [], { ...upstreamEnv, PORT: '3002' });

const cases = [
  '/api/search?term=hello',
  '/api/search?term=hello',                // second call: served from anim cache
  '/api/search?term=hello&animation=0',
  '/api/search?term=hello+world&limit=3',
  '/api/search?term=hello&limit=abc',
  '/api/search?term=hello&limit=999',
  '/api/search?term=' + encodeURIComponent('https://music.apple.com/us/album/x/5003?i=500303&uo=4'),
  '/api/search?term=' + encodeURIComponent('https://music.apple.com/us/album/x/5004'),
  '/api/search?term=',
  '/api/search',
  '/api/debug?id=5000&kind=album',
  '/api/debug?term=' + encodeURIComponent('https://music.apple.com/us/song/x/123'),
  '/api/debug',
  '/api/stars',
  '/api/stars',
];

let failed = 0;
try {
  await Promise.all([waitUp(MOCK + '/us/browse'), waitUp('http://127.0.0.1:3001/'), waitUp('http://127.0.0.1:3002/')]);
  for (const c of cases) {
    const [a, b] = await Promise.all([3001, 3002].map(async (port) => {
      const r = await fetch(`http://127.0.0.1:${port}${c}`);
      return { status: r.status, body: await r.json() };
    }));
    const ok = isDeepStrictEqual(a, b);
    if (!ok) failed++;
    console.log(`${ok ? 'PASS' : 'FAIL'}  ${a.status}  ${c}`);
    if (!ok) {
      console.log('  node:', JSON.stringify(a).slice(0, 600));
      console.log('  rust:', JSON.stringify(b).slice(0, 600));
    }
  }
  for (const f of ['/', '/app.js', '/style.css']) {
    const [a, b] = await Promise.all([3001, 3002].map(async (port) => {
      const r = await fetch(`http://127.0.0.1:${port}${f}`);
      return { status: r.status, body: Buffer.from(await r.arrayBuffer()).toString('base64') };
    }));
    const ok = isDeepStrictEqual(a, b);
    if (!ok) failed++;
    console.log(`${ok ? 'PASS' : 'FAIL'}  ${a.status}  static ${f}`);
  }
  // cold path: ids are fresh per request, so compare shape with ids masked
  const mask = (o) => JSON.parse(JSON.stringify(o).replace(/\d{7,}/g, '0'));
  const [a, b] = await Promise.all([3001, 3002].map(async (port) =>
    mask(await (await fetch(`http://127.0.0.1:${port}/api/search?term=cold`)).json())));
  const ok = isDeepStrictEqual(a, b);
  if (!ok) failed++;
  console.log(`${ok ? 'PASS' : 'FAIL'}  200  /api/search?term=cold (ids masked)`);
} finally {
  procs.forEach((p) => p.kill());
}
console.log(failed ? `\n${failed} mismatch(es)` : '\nall responses match');
process.exit(failed ? 1 : 0);
