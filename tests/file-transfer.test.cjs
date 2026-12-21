// Offline integration: real MCP process and HTTP downloads; no tunnel or ChatGPT.
const {test}=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),cp=require('node:child_process'),crypto=require('node:crypto'),http=require('node:http');
const {pipeline}=require('node:stream/promises');
const binary=process.env.CHATGPT_USE_TEST_BINARY||path.resolve(__dirname,'../target/release/chatgpt-use'+(process.platform==='win32'?'.exe':''));
const digest=async p=>{const h=crypto.createHash('sha256');for await(const b of fs.createReadStream(p))h.update(b);return h.digest('hex');};
test('real MCP HTTP exports and imports, including a 270 MiB streamed download',{timeout:120000},async()=>{
  const dir=fs.mkdtempSync(path.join(os.tmpdir(),'transfer-e2e-')),root=path.join(dir,'workspace'),allowed=path.join(dir,'allowed');fs.mkdirSync(root);fs.mkdirSync(allowed);
  const upstream=http.createServer((q,s)=>{s.writeHead(200,{'content-length':'5'});s.end('hello');});await new Promise(r=>upstream.listen(0,'127.0.0.1',r));
  const sourceUrl='http://127.0.0.1:'+upstream.address().port+'/file';
  const reserve=http.createServer();await new Promise(r=>reserve.listen(0,'127.0.0.1',r));const port=reserve.address().port;await new Promise(r=>reserve.close(r));
  const child=cp.spawn(binary,['mcp','--host','127.0.0.1','--port',String(port),'--cwd',root,'--allow-root',allowed,'--profile','full','--permission-mode','trusted','--auth-mode','token','--token','fixture-token'],{windowsHide:true,stdio:['ignore','pipe','pipe'],env:{...process.env,CHATGPT_USE_PUBLIC_URL:'https://transfer.example.test',CHATGPT_USE_IMPORT_URLS:JSON.stringify([sourceUrl]),CHATGPT_USE_EXPORT_MAX_BYTES:String(300*1024*1024)}});
  let logs='',spawnError;child.on('error',e=>spawnError=e);child.stderr.on('data',b=>logs+=b);child.stdout.resume();
  const base='http://127.0.0.1:'+port;
  const rpc=async(name,args={})=>{const r=await fetch(base+'/mcp',{method:'POST',headers:{authorization:'Bearer fixture-token','content-type':'application/json'},body:JSON.stringify({jsonrpc:'2.0',id:1,method:'tools/call',params:{name,arguments:args}})});assert.equal(r.status,200);const v=await r.json();assert.ok(v.result,JSON.stringify(v));return v.result;};
  const good=async(n,a)=>{const r=await rpc(n,a);assert.equal(r.isError,false,JSON.stringify(r));return JSON.parse(r.content[0].text);};
  const bad=async(n,a)=>assert.equal((await rpc(n,a)).isError,true,n);
  // Route the returned HTTPS path to the loopback listener. Public TLS/tunnel
  // reachability is deliberately not claimed by this isolated test.
  const local=e=>{const u=new URL(e.download_url);assert.equal(u.origin,'https://transfer.example.test');return base+u.pathname;};
  try{
    for(let n=0;;n++){if(spawnError)throw spawnError;if(child.exitCode!==null)throw new Error(logs);try{await good('list_exports');break;}catch(e){if(n>100)throw e;await new Promise(r=>setTimeout(r,50));}}
    const texts=['small.txt','file with spaces.txt','ملف عربي.txt','symbols #&%.txt','transfer-test.zip'];
    fs.writeFileSync(path.join(root,'small.txt'),'hello\n');await good('zip_paths',{paths:['small.txt'],path:'transfer-test.zip'});
    for(const name of texts){if(!fs.existsSync(path.join(root,name)))fs.writeFileSync(path.join(root,name),'Unicode and binary \0 content');const e=await good('export_file',{path:name});assert.equal(e.success,true);assert.ok(Number.isFinite(Date.parse(e.expires_at)));assert.equal(JSON.stringify(e).includes(root),false);assert.match(e.export_id,/^[a-f0-9]{64}$/);
      const r=await fetch(local(e));assert.equal(r.status,200);assert.equal(r.headers.get('content-type'),name.endsWith('.zip')?'application/zip':'text/plain; charset=utf-8');assert.ok(r.headers.get('content-disposition').includes("filename*=UTF-8''"+encodeURIComponent(name)));const dest=path.join(dir,'download');await pipeline(r.body,fs.createWriteStream(dest));assert.equal(await digest(dest),e.sha256);assert.equal(await digest(path.join(root,name)),e.sha256);
      const part=await fetch(local(e),{headers:{range:'bytes=1-3'}});assert.equal(part.status,206);assert.deepEqual(Buffer.from(await part.arrayBuffer()),fs.readFileSync(path.join(root,name)).subarray(1,4));
      const head=await fetch(local(e),{method:'HEAD'});assert.equal(head.status,200);assert.equal(Number(head.headers.get('content-length')),e.size);
      assert.equal((await fetch(local(e),{headers:{range:'bytes=999999-'}})).status,416);
      assert.equal((await fetch(local(e)+'/../other')).status,404);
      assert.equal((await good('revoke_export',{export_id:e.export_id})).revoked,true);assert.equal((await fetch(local(e))).status,404);assert.ok(fs.existsSync(path.join(root,name)));
    }
    assert.equal((await fetch(base+'/files/'+'0'.repeat(64)+'/small.txt')).status,404);
    for(const p of ['../outside.txt','.git/config',path.join(dir,'outside.txt')])await bad('export_file',{path:p});
    fs.writeFileSync(path.join(allowed,'external.txt'),'allowed');const ext=await good('export_file',{path:path.join(allowed,'external.txt')});assert.equal(await (await fetch(local(ext))).text(),'allowed');
    const exp=await good('export_file',{path:'small.txt',ttl_seconds:1});await new Promise(r=>setTimeout(r,1100));assert.equal((await fetch(local(exp))).status,404);
    const snap=await good('transfer_file',{direction:'to_chat',path:'small.txt'});fs.writeFileSync(path.join(root,'small.txt'),'changed');assert.equal(await (await fetch(local(snap))).text(),'hello\n');
    const large=path.join(root,'large.bin');const fd=fs.openSync(large,'wx');fs.ftruncateSync(fd,270*1024*1024);fs.closeSync(fd);const big=await good('export_file',{path:'large.bin'});assert.equal(big.size,270*1024*1024);const r=await fetch(local(big));assert.equal(r.status,200);const dest=path.join(dir,'large-downloaded.bin');await pipeline(r.body,fs.createWriteStream(dest));assert.equal(await digest(dest),big.sha256);assert.equal(await digest(large),big.sha256);await good('revoke_export',{export_id:big.export_id});assert.equal((await fetch(local(big))).status,404);
    const imported=await good('transfer_file',{direction:'to_pc',source_url:sourceUrl,destination:'incoming/url.txt'});assert.equal(imported.size,5);assert.equal(fs.readFileSync(path.join(root,'incoming/url.txt'),'utf8'),'hello');await bad('import_chat_file',{source_url:sourceUrl,destination:'incoming/url.txt'});await bad('import_chat_file',{source_url:sourceUrl,destination:'wrong.txt',sha256:'0'.repeat(64)});assert.equal(fs.existsSync(path.join(root,'wrong.txt')),false);
    const u=await good('import_chat_file',{destination:'incoming/chunk.txt',size:5,sha256:crypto.createHash('sha256').update('hello').digest('hex')});await good('upload_chunk',{upload_id:u.upload_id,offset:0,data_base64:Buffer.from('hello').toString('base64')});await good('finish_upload',{upload_id:u.upload_id});assert.equal(fs.readFileSync(path.join(root,'incoming/chunk.txt'),'utf8'),'hello');
    const cancelled=await good('import_chat_file',{destination:'cancel.txt',size:5});await good('cancel_upload',{upload_id:cancelled.upload_id});await bad('finish_upload',{upload_id:cancelled.upload_id});
    const old=await good('share_file',{path:'small.txt'});assert.equal(Buffer.from((await good('read_shared_file',{handle:old.handle})).data_base64,'base64').toString(),'changed');await good('revoke_shared_file',{handle:old.handle});
    const list=await good('list_exports');assert.ok(list.exports.length);assert.equal(JSON.stringify(list).includes(root),false);
    // MCP still requires connector authentication; downloads use only capabilities.
    assert.equal((await fetch(base+'/mcp',{method:'POST',headers:{'content-type':'application/json'},body:'{}'})).status,401);
  }finally{if(child.pid&&child.exitCode===null){try{for(const e of (await good('list_exports')).exports)await good('revoke_export',{export_id:e.export_id});}catch{}}child.kill();await new Promise(r=>{if(child.exitCode!==null)return r();child.once('exit',r);});await new Promise(r=>upstream.close(r));assert.ok(path.resolve(dir).startsWith(os.tmpdir()));fs.rmSync(dir,{recursive:true,force:true});}
});
