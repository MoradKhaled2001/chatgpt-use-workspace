async function info(p){
  const s=fs.statSync(p);if(!s.isFile())return {path:p,type:'directory',inside_workspace:within(root,p),allowed:true};
  if(s.size>LIMIT)fail('file exceeds 256 MiB hashing limit');
  const hash=crypto.createHash('sha256');let count=0;for await(const b of fs.createReadStream(p)){count+=b.length;if(count>LIMIT)fail('file grew beyond hashing limit');hash.update(b);}if(count!==s.size)fail('file changed during metadata scan; retry');
  let dimensions=null;
  const fd=fs.openSync(p,'r'),header=Buffer.alloc(32);try{fs.readSync(fd,header,0,32,0);}finally{fs.closeSync(fd);}
  if(s.size>=24&&header.subarray(0,8).equals(Buffer.from([137,80,78,71,13,10,26,10]))&&header.subarray(12,16).toString()==='IHDR')dimensions={width:header.readUInt32BE(16),height:header.readUInt32BE(20)};
  return {path:p,type:'file',size:s.size,mime:mime(p),modified:s.mtime.toISOString(),sha256:hash.digest('hex'),dimensions,inside_workspace:within(root,p),allowed:true};
}
handlers.file_info=a=>info(resolve(str(a,'path')));
handlers.share_file=async a=>{
  const p=resolve(str(a,'path'));const metadata=await info(p);if(metadata.type!=='file')fail('regular file required');
  if(shares.size>=32)fail('32 active exports; revoke or wait for expiration');
  if([...shares.values()].reduce((n,s)=>n+s.size,0)+metadata.size>LIMIT)fail('export snapshots exceed 256 MiB; revoke an export');
  const handle=id(),expires=Date.now()+num(a,'ttl_seconds',900,1,3600)*1000,snapshot=path.join(state,handle);
  const data=read(p,LIMIT);if(sha(data)!==metadata.sha256)fail('source changed while sharing; retry');
  try{fs.writeFileSync(snapshot,data,{flag:'wx',mode:0o600});}catch(e){try{fs.unlinkSync(snapshot);}catch{}throw e;}
  shares.set(handle,{p:snapshot,size:metadata.size,sha256:metadata.sha256,expires});record(p,'export');
  return {...metadata,handle,resource_uri:'chatgpt-use://artifact/'+handle,expires:new Date(expires).toISOString(),transfer:'Use read_shared_file with offset/max_bytes. This resource URI is a handle, not a public download URL.'};
};
handlers.read_shared_file=async a=>{
  const s=shares.get(str(a,'handle'));if(!s)fail('unknown or expired export');
  const offset=num(a,'offset',0,0,s.size),count=Math.min(num(a,'max_bytes',196608,1,196608),s.size-offset);
  const b=Buffer.alloc(count),fd=fs.openSync(s.p,'r');try{fs.readSync(fd,b,0,count,offset);}finally{fs.closeSync(fd);}
  return {data_base64:b.toString('base64'),next_offset:offset+count,eof:offset+count===s.size,sha256:s.sha256};
};
handlers.revoke_shared_file=a=>{const key=str(a,'handle'),s=shares.get(key);if(s)fs.unlinkSync(s.p);return {revoked:shares.delete(key)};};
handlers.begin_upload=a=>{
  const dest=resolve(str(a,'path'));if(fs.existsSync(dest))fail('destination exists');
  if(uploads.size>=8)fail('8 uploads already active');
  const size=num(a,'size',undefined,0,LIMIT),checksum=a.sha256;
  if(checksum!==undefined&&!/^[a-f0-9]{64}$/i.test(checksum))fail('invalid SHA-256');
  if([...uploads.values()].reduce((n,u)=>n+u.size,0)+size>LIMIT)fail('total upload reservation exceeds 256 MiB');
  const upload_id=id(),tmp=path.join(state,upload_id);fs.writeFileSync(tmp,'',{flag:'wx',mode:0o600});
  uploads.set(upload_id,{dest,tmp,size,received:0,checksum,expires:Date.now()+3600000});return {upload_id,max_chunk_bytes:196608,expires_in_seconds:3600};
};
handlers.upload_chunk=a=>{
  const u=uploads.get(str(a,'upload_id'));if(!u)fail('unknown or expired upload');
  if(num(a,'offset',undefined,0,LIMIT)!==u.received)fail('offset mismatch; chunks must be sequential');
  const s=str(a,'data_base64');if(s.length>262144||!/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(s))fail('invalid or oversized base64 chunk');
  const b=Buffer.from(s,'base64');if(u.received+b.length>u.size)fail('chunk exceeds declared size');
  fs.appendFileSync(u.tmp,b);u.received+=b.length;return {received:u.received,remaining:u.size-u.received};
};
handlers.finish_upload=async a=>{
  const key=str(a,'upload_id'),u=uploads.get(key);if(!u)fail('unknown or expired upload');
  if(u.received!==u.size)fail('upload incomplete');
  const data=read(u.tmp,LIMIT);if(u.checksum&&sha(data)!==u.checksum.toLowerCase()){fs.unlinkSync(u.tmp);uploads.delete(key);fail('checksum mismatch; partial upload discarded');}
  const p=put(u.dest,data);fs.unlinkSync(u.tmp);uploads.delete(key);record(p,'upload');return info(p);
};
handlers.cancel_upload=a=>{const key=str(a,'upload_id'),u=uploads.get(key);if(u)fs.unlinkSync(u.tmp);return {cancelled:uploads.delete(key)};};
handlers.copy_file=async a=>{const src=resolve(str(a,'source')),dest=put(str(a,'destination'),read(src,LIMIT));record(dest,'copy');return info(dest);};
handlers.move_file=async a=>{const src=resolve(str(a,'source')),r=await handlers.copy_file(a);try{fs.unlinkSync(resolve(src));}catch(e){return {...r,source_removed:false,error:e.message};}return {...r,source_removed:true};};
handlers.artifact_registry=()=>({artifacts:registry,scope:'current worker session; files remain on disk after restart'});
function localUrl(s) {
  let u;try{u=new URL(s);}catch{fail('invalid URL');}
  if(!['http:','https:'].includes(u.protocol)||u.username||u.password)fail('HTTP(S) without URL credentials required');
  // Literal loopback only: no DNS rebinding, metadata service or external exfiltration.
  if(!['127.0.0.1','[::1]'].includes(u.hostname))fail('only literal loopback URLs permitted (127.0.0.1 or [::1])');
  return u;
}
async function request(a){
  trusted();const u=localUrl(str(a,'url'));const method=(a.method||'GET').toUpperCase();
  if(!['GET','HEAD','POST','PUT','PATCH','DELETE','OPTIONS'].includes(method))fail('unsupported HTTP method');
  const headers=a.headers||{};if(typeof headers!=='object'||Array.isArray(headers))fail('headers must be an object');
  const body=a.json!==undefined?JSON.stringify(a.json):a.body;
  if(body!==undefined&&(typeof body!=='string'||Buffer.byteLength(body)>TEXT))fail('body exceeds 64 KiB');
  if(a.json!==undefined)headers['content-type']='application/json';
  const timeout=AbortSignal.timeout(15000),r=await fetch(u,{method,headers,body,redirect:'error',signal:timeout});
  const max=num(a,'max_bytes',1024*1024,1,16*1024*1024);let size=0;const chunks=[];
  if(r.body)for await(const b of r.body){size+=b.length;if(size>max)fail('HTTP response exceeds max_bytes');chunks.push(Buffer.from(b));}
  const data=Buffer.concat(chunks);return {status:r.status,headers:Object.fromEntries([...r.headers].filter(([k])=>!['set-cookie','authorization','proxy-authorization'].includes(k))),data};
}
handlers.http_request=async a=>{const r=await request(a);return {status:r.status,headers:r.headers,body:r.data.toString('utf8').slice(0,TEXT),truncated:r.data.length>TEXT,bytes:r.data.length};};
handlers.save_http_response=handlers.import_file_from_url=async a=>{const r=await request({...a,method:'GET'});if(r.status<200||r.status>=300)fail(`HTTP ${r.status}`);if(a.sha256&&sha(r.data)!==a.sha256.toLowerCase())fail('checksum mismatch');const p=put(str(a,'path'),r.data);record(p,'download');return {...await info(p),status:r.status};};

// High-level import delegates reservation, validation, publication and cleanup
// to the existing upload tools. Exact URL grants are host configuration only.
handlers.import_chat_file=async a=>{
  const destination=str(a,'destination');
  if(a.source_url===undefined){const u=handlers.begin_upload({path:destination,size:a.size,sha256:a.sha256});return {...u,mode:'chunked',next_tool:'upload_chunk',finish_tool:'finish_upload',cancel_tool:'cancel_upload'};}
  trusted();
  const source=str(a,'source_url');let allowed;
  try{allowed=JSON.parse(importUrls);}catch{fail('CHATGPT_USE_IMPORT_URLS must be a JSON array of exact allowed URLs');}
  if(!Array.isArray(allowed)||!allowed.includes(source))fail('source_url is not explicitly allowed in CHATGPT_USE_IMPORT_URLS; use chunked upload instead');
  let u;try{u=new URL(source);}catch{fail('invalid source_url');}
  if(u.username||u.password||u.hash||!(u.protocol==='https:'||(u.protocol==='http:'&&['127.0.0.1','[::1]'].includes(u.hostname))))fail('HTTPS URL required (literal loopback HTTP allowed for testing); no credentials or fragments');
  resolve(destination);if(fs.existsSync(resolve(destination)))fail('destination exists');
  if(a.sha256!==undefined&&!/^[a-f0-9]{64}$/i.test(a.sha256))fail('invalid SHA-256');
  let r;try{r=await fetch(u,{redirect:'error',signal:AbortSignal.timeout(20000)});}catch{fail('URL import failed; use an accessible URL or chunked upload');}
  let upload;
  try{
    if(!r.ok)fail(`HTTP ${r.status}`);
    const length=r.headers.get('content-length');
    const size=a.size===undefined?(length===null?undefined:Number(length)):a.size;
    if(size===undefined)fail('source has no Content-Length; provide size or use chunked upload');
    upload=handlers.begin_upload({path:destination,size,sha256:a.sha256});let offset=0;
    if(r.body)for await(const bytes of r.body){for(let n=0;n<bytes.length;n+=196608){const b=Buffer.from(bytes.subarray(n,n+196608));handlers.upload_chunk({upload_id:upload.upload_id,offset,data_base64:b.toString('base64')});offset+=b.length;}}
    return {...await handlers.finish_upload({upload_id:upload.upload_id}),mode:'url',success:true};
  }catch(e){if(upload)handlers.cancel_upload({upload_id:upload.upload_id});if(!r.bodyUsed)await r.body?.cancel();throw new Error('Import failed: '+(String(e.message).includes('https:')?'URL transfer failed':e.message));}
};
handlers.transfer_file=a=>{if(a.direction!=='to_pc')fail('to_chat exports are provided by the Rust MCP server');return handlers.import_chat_file(a);};
