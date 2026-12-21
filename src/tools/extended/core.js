'use strict';
// Embedded in the Rust binary. No network or project code runs at startup.
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const crypto = require('node:crypto');
const cp = require('node:child_process');
const readline = require('node:readline');
const handlers = Object.create(null);
const LIMIT = 256 * 1024 * 1024;
const TEXT = 64 * 1024;
let root, roots = [], state, permission, importUrls = '[]';
const uploads = new Map(), shares = new Map(), watches = new Map();
const children = new Set();
const registry = [];
// Rust canonicalize() uses extended-length Windows paths; Node's JS realpath
// implementation mishandles these on some versions. Normalize after native I/O.
function canonical(p){let s=fs.realpathSync.native(p);if(process.platform==='win32'){if(s.startsWith('\\\\?\\UNC\\'))s='\\\\'+s.slice(8);else if(s.startsWith('\\\\?\\'))s=s.slice(4);}return s;}
const id = () => crypto.randomBytes(24).toString('hex');
const sha = b => crypto.createHash('sha256').update(b).digest('hex');
const fail = message => { throw new Error(message); };
const str = (a, k) => typeof a[k] === 'string' && a[k].length ? a[k] : fail(`${k}: nonempty string required`);
const num = (a, k, d, min, max) => {
  const v = a[k] === undefined ? d : a[k];
  if (!Number.isSafeInteger(v) || v < min || v > max) fail(`${k}: expected integer ${min}..${max}`);
  return v;
};
function within(base, p) { const rel = path.relative(base, p); return rel === '' || (!rel.startsWith('..' + path.sep) && rel !== '..' && !path.isAbsolute(rel)); }
function resolve(name, external = true) {
  if (typeof name !== 'string' || !name || name.includes('\0')) fail('invalid path');
  const norm = name.replace(/\\/g, '/');
  const parts = norm.replace(/^[A-Za-z]:\//, '').split('/');
  for (const s of parts) {
    if (s === '..' || s.toLowerCase() === '.git' || (s !== '.' && /[. ]$/.test(s)) || /[:*?"<>|]/.test(s) || /^(con|prn|aux|nul|conin\$|conout\$|com[0-9]|lpt[0-9])(?:\.|$)/i.test(s)) fail('unsafe path component');
  }
  const p = path.resolve(root, name);
  const base = [root, ...(external ? roots : [])].find(r => within(r, p));
  if (!base) fail('path is outside workspace and allowed roots');
  let cur = base;
  for (const s of path.relative(base, p).split(path.sep).filter(Boolean)) {
    cur = path.join(cur, s);
    try {
      if (fs.lstatSync(cur).isSymbolicLink()) fail('symlink/reparse path rejected');
      const real = canonical(cur);
      if (!within(base, real) || path.relative(base, real).split(path.sep).some(x => x.toLowerCase() === '.git')) fail('canonical path escapes allowed root');
    } catch (e) { if (e.code !== 'ENOENT') throw e; }
  }
  return p;
}
function read(p, limit = TEXT) {
  if (!fs.statSync(p).isFile() || fs.statSync(p).size > limit) fail(`regular file required, maximum ${limit} bytes`);
  const fd=fs.openSync(p,'r'),chunks=[];let size=0;
  try{while(true){const b=Buffer.alloc(Math.min(65536,limit+1-size)),n=fs.readSync(fd,b,0,b.length,null);if(!n)break;size+=n;if(size>limit)fail(`file exceeds ${limit} bytes`);chunks.push(b.subarray(0,n));}return Buffer.concat(chunks);}finally{fs.closeSync(fd);}
}
function put(dest, bytes) {
  dest = resolve(dest);
  if (fs.existsSync(dest)) fail('destination exists; choose a new path');
  fs.mkdirSync(path.dirname(dest), {recursive:true});
  resolve(dest);
  const tmp = path.join(path.dirname(dest), '.chatgpt-use-' + id() + '.tmp');
  try {
    fs.writeFileSync(tmp, bytes, {flag:'wx', mode:0o600});
    // link is an atomic no-replace publish on Windows and Unix, same filesystem.
    fs.linkSync(tmp, resolve(dest));
  } finally { if (fs.existsSync(tmp)) fs.unlinkSync(tmp); }
  return dest;
}
const mime = p => ({apk:'application/vnd.android.package-archive',aab:'application/octet-stream',zip:'application/zip',png:'image/png',jpg:'image/jpeg',jpeg:'image/jpeg',webp:'image/webp',svg:'image/svg+xml',pdf:'application/pdf',json:'application/json',txt:'text/plain',log:'text/plain'}[path.extname(p).slice(1).toLowerCase()] || 'application/octet-stream');
function record(p, kind) { const entry = {path:p,kind,time:new Date().toISOString()}; registry.push(entry); if(registry.length>200) registry.shift(); return entry; }
function trusted() { if(permission === 'safe') fail('requires trusted or dangerous permission mode; this backend can execute project code or access network/devices'); }
function available(program) {
  if(path.isAbsolute(program)){try{return fs.statSync(program).isFile()?program:null;}catch{return null;}}
  const paths = (process.env.PATH || '').split(path.delimiter);
  const ext = process.platform === 'win32' ? (process.env.PATHEXT || '.EXE;.CMD;.BAT').split(';') : [''];
  for(const d of paths) if(path.isAbsolute(d)) for(const e of ['',...ext]) { const p=path.join(d,program+e); try {if(!within(root,p)&&fs.statSync(p).isFile()) return p;} catch {} }
  return null;
}
function run(program, args = [], opts = {}) {
  const exe = available(program);
  if(!exe) return Promise.reject(new Error(`${program} unavailable; install it and add it to the server PATH`));
  // .cmd/.bat require cmd.exe; never interpolate user arguments into that shell.
  if(/\.(cmd|bat)$/i.test(exe)) return Promise.reject(new Error(`${program} is a shell wrapper; use the managed process workflow or configure a native executable`));
  return new Promise((ok,no) => {
    const env={...process.env};if(program==='git')for(const k of Object.keys(env))if(k.toUpperCase().startsWith('GIT_'))delete env[k];
    if(program==='git'){env.GIT_TERMINAL_PROMPT='0';env.GIT_OPTIONAL_LOCKS='0';}
    const child=cp.spawn(exe,args,{cwd:root,windowsHide:true,stdio:['pipe','pipe','pipe'],env,...opts});
    children.add(child);
    let out=[],err=[],size=0,done=false;
    const timer=setTimeout(()=>{child.kill(); finish(new Error(`${program} timed out`));},20000);
    function finish(e,v){if(done)return;done=true;clearTimeout(timer);children.delete(child);e?no(e):ok(v);}
    child.on('error',e=>finish(e));
    for(const [stream,buf] of [[child.stdout,out],[child.stderr,err]]) stream.on('data',b=>{size+=b.length;if(size>2*1024*1024){child.kill();finish(new Error('backend output exceeds 2 MiB'));}else buf.push(b);});
    child.on('close',code=>finish(null,{exit_code:code,stdout:Buffer.concat(out),stderr:Buffer.concat(err).toString('utf8').slice(0,TEXT)}));
    child.stdin.end(opts.input || '');
  });
}
async function checked(program,args,opts){const r=await run(program,args,opts);if(r.exit_code!==0)fail(`${program} failed (${r.exit_code}): ${r.stderr}`);return r.stdout;}
function clean() {
  const now=Date.now();
  for(const [key,u] of uploads) if(u.expires<now){try{fs.unlinkSync(u.tmp);}catch{}uploads.delete(key);}
  for(const [key,s] of shares) if(s.expires<now){try{fs.unlinkSync(s.p);}catch{}shares.delete(key);}
  for(const [key,w] of watches) if(w.expires<now) watches.delete(key);
}
setInterval(clean,60000).unref();
async function dispatch(q) {
  if(!root) {
    importUrls=q.import_urls||'[]';
    root=canonical(q.root);
    roots=(q.roots||[]).map(p=>canonical(p));
    // Clean only recognizably owned, old, dead-worker directories. Never recurse
    // into arbitrary trees or follow a link during cleanup.
    for(const name of fs.readdirSync(os.tmpdir()).filter(n=>/^chatgpt-use-worker-\d+-[a-f0-9]{48}$/.test(n)).slice(0,100)){
      const p=path.join(os.tmpdir(),name);try{const st=fs.lstatSync(p);if(st.isSymbolicLink()||!st.isDirectory()||Date.now()-st.mtimeMs<86400000)continue;
        let alive=true;try{process.kill(Number(name.split('-')[3]),0);}catch(e){if(e.code==='ESRCH')alive=false;}if(alive)continue;
        const files=fs.readdirSync(p);if(files.some(n=>! /^[a-f0-9]{48}(?:\.(?:png|jpe?g|webp))?$/i.test(n)||!fs.lstatSync(path.join(p,n)).isFile()||fs.lstatSync(path.join(p,n)).isSymbolicLink()))continue;
        for(const n of files)fs.unlinkSync(path.join(p,n));fs.rmdirSync(p);
      }catch{}
    }
    state=path.join(os.tmpdir(),`chatgpt-use-worker-${process.pid}-${id()}`); fs.mkdirSync(state,{mode:0o700});
  }
  if(canonical(q.root)!==root) fail('worker workspace mismatch');
  permission=q.permission;
  clean();
  const fn=handlers[q.name];if(!fn)fail('unknown extended tool');
  return await fn(q.input||{});
}
function shutdown(){for(const c of children)c.kill();for(const u of uploads.values())try{fs.unlinkSync(u.tmp);}catch{}for(const s of shares.values())try{fs.unlinkSync(s.p);}catch{}if(state)try{fs.rmdirSync(state);}catch{}}
process.on('exit',shutdown);
let queue=Promise.resolve();
readline.createInterface({input:process.stdin,crlfDelay:Infinity}).on('line',line=>{
  queue=queue.then(async()=>{try{const result=await dispatch(JSON.parse(line));const s=JSON.stringify({ok:true,result});if(Buffer.byteLength(s)>2*1024*1024)fail('response exceeds 2 MiB');process.stdout.write(s+'\n');}catch(e){process.stdout.write(JSON.stringify({ok:false,error:String(e.message||e).slice(0,4096)})+'\n');}});
}).on('close',()=>queue.finally(()=>process.exit(0)));
