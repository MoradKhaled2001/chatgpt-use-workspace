function crc32(b){let c=0xffffffff;for(const byte of b){c^=byte;for(let n=0;n<8;n++)c=(c>>>1)^((c&1)?0xedb88320:0);}return (c^0xffffffff)>>>0;}
handlers.zip_paths=async a=>{
  if(!Array.isArray(a.paths)||!a.paths.length||a.paths.length>1000)fail('paths must be 1..1000 explicit regular files');
  const entries=[],locals=[],central=[];let offset=0,total=0;const seen=new Set();
  for(const name of a.paths){const p=resolve(name),b=read(p,16*1024*1024);total+=b.length;if(total>64*1024*1024)fail('ZIP inputs exceed 64 MiB');const rel=within(root,p)?path.relative(root,p):path.basename(p);if(seen.has(rel.toLowerCase()))fail('duplicate archive path');seen.add(rel.toLowerCase());const n=Buffer.from(rel.replace(/\\/g,'/'));if(n.length>4096)fail('archive path too long');const crc=crc32(b);
    const h=Buffer.alloc(30);h.writeUInt32LE(0x04034b50);h.writeUInt16LE(20,4);h.writeUInt16LE(0x800,6);h.writeUInt32LE(crc,14);h.writeUInt32LE(b.length,18);h.writeUInt32LE(b.length,22);h.writeUInt16LE(n.length,26);locals.push(h,n,b);
    const c=Buffer.alloc(46);c.writeUInt32LE(0x02014b50);c.writeUInt16LE(20,4);c.writeUInt16LE(20,6);c.writeUInt16LE(0x800,8);c.writeUInt32LE(crc,16);c.writeUInt32LE(b.length,20);c.writeUInt32LE(b.length,24);c.writeUInt16LE(n.length,28);c.writeUInt32LE(offset,42);central.push(c,n);offset+=h.length+n.length+b.length;entries.push(rel);
  }
  const dir=Buffer.concat(central),end=Buffer.alloc(22);end.writeUInt32LE(0x06054b50);end.writeUInt16LE(entries.length,8);end.writeUInt16LE(entries.length,10);end.writeUInt32LE(dir.length,12);end.writeUInt32LE(offset,16);
  const dest=put(str(a,'path'),Buffer.concat([...locals,dir,end]));record(dest,'zip');return {...await info(dest),entries};
};
handlers.unzip_archive=a=>{
  const b=read(resolve(str(a,'path')),64*1024*1024),dest=resolve(str(a,'destination'));let end=-1;
  for(let i=b.length-22;i>=Math.max(0,b.length-65557);i--)if(b.readUInt32LE(i)===0x06054b50&&i+22+b.readUInt16LE(i+20)===b.length){end=i;break;}
  if(end<0)fail('ZIP end record missing');const count=b.readUInt16LE(end+10),start=b.readUInt32LE(end+16);
  if(count>1000||b.readUInt16LE(end+4)||b.readUInt16LE(end+6)||start>=end||start+b.readUInt32LE(end+12)!==end)fail('unsupported split/ZIP64/oversized archive');
  const staged=[],seen=new Set();let cur=start,total=0;
  for(let i=0;i<count;i++){
    if(cur+46>end||b.readUInt32LE(cur)!==0x02014b50)fail('invalid ZIP directory');
    const flags=b.readUInt16LE(cur+8),method=b.readUInt16LE(cur+10),crc=b.readUInt32LE(cur+16),packed=b.readUInt32LE(cur+20),size=b.readUInt32LE(cur+24),nl=b.readUInt16LE(cur+28),el=b.readUInt16LE(cur+30),cl=b.readUInt16LE(cur+32),mode=b.readUInt32LE(cur+38)>>>16,off=b.readUInt32LE(cur+42);
    if(cur+46+nl+el+cl>end)fail('truncated central directory');const name=b.subarray(cur+46,cur+46+nl).toString('utf8');cur+=46+nl+el+cl;
    if((flags&1)||![0,8].includes(method)||(mode&0xf000)===0xa000)fail('encrypted, symlink or unsupported compression entry');
    if(name.startsWith('/')||name.startsWith('\\')||/^[A-Za-z]:/.test(name))fail('absolute archive path rejected');
    const p=resolve(path.join(dest,name));if(!within(dest,p)||name.replace(/\\/g,'/').split('/').includes('..'))fail('archive traversal rejected');
    if(seen.has(p.toLowerCase()))fail('duplicate archive member');seen.add(p.toLowerCase());
    if(name.endsWith('/'))continue;
    if(fs.existsSync(p))fail('extraction destination file exists');total+=size;if(size>16*1024*1024||total>64*1024*1024)fail('expanded archive exceeds limits');
    if(off+30>start||b.readUInt32LE(off)!==0x04034b50)fail('invalid local ZIP header');const begin=off+30+b.readUInt16LE(off+26)+b.readUInt16LE(off+28);if(begin+packed>start)fail('invalid ZIP content bounds');
    const content=b.subarray(begin,begin+packed),data=method===0?Buffer.from(content):require('node:zlib').inflateRawSync(content,{maxOutputLength:16*1024*1024});
    if(data.length!==size||crc32(data)!==crc)fail('ZIP size/CRC mismatch');staged.push({p,data});
  }
  const created=[];try{for(const s of staged){put(s.p,s.data);created.push(s.p);}}catch(e){for(const p of created.reverse())try{fs.unlinkSync(resolve(p));}catch{}throw e;}
  return {files:created,bytes:total,note:'All members validated before writes; new files removed on failure; empty directories may remain.'};
};
for(const name of ['image_resize','image_convert','image_compress','strip_image_metadata'])handlers[name]=async a=>{
  trusted();const source=resolve(str(a,'source')),dest=resolve(str(a,'path'));
  for(const p of [source,dest])if(!/\.(png|jpe?g|webp)$/i.test(p))fail('image tools support PNG/JPEG/WEBP only');
  const input=path.join(state,id()+path.extname(source)),output=path.join(state,id()+path.extname(dest));fs.writeFileSync(input,read(source,16*1024*1024),{flag:'wx'});
  const args=['-limit','memory','128MiB','-limit','map','256MiB','-limit','disk','256MiB','-limit','width','20000','-limit','height','20000',input];
  if(name==='image_resize')args.push('-resize',`${num(a,'width',undefined,1,8192)}x${num(a,'height',undefined,1,8192)}>`);
  if(name==='image_compress')args.push('-quality',String(num(a,'quality',80,1,100)));
  args.push('-strip',output);
  try{await checked('magick',args);put(dest,read(output,16*1024*1024));record(dest,'image');return info(dest);}finally{for(const p of [input,output])try{fs.unlinkSync(p);}catch{}}
};
function database(a){const p=resolve(str(a,'path'));if(!fs.statSync(p).isFile())fail('SQLite file required');const {DatabaseSync}=require('node:sqlite');const db=new DatabaseSync(p,{readOnly:true,enableLoadExtension:false,timeout:1000});db.exec('PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;');return db;}
handlers.db_schema=a=>{const db=database(a);try{return {objects:db.prepare("SELECT type,name,tbl_name,sql FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%' LIMIT 200").all()};}finally{db.close();}};
handlers.db_query_readonly=a=>{const sql=str(a,'sql');if(sql.length>16000||!/^\s*SELECT\b/i.test(sql)||sql.includes(';'))fail('single SELECT statement required, no semicolons');const db=database(a);try{const rows=[];let bytes=0;for(const row of db.prepare(sql).iterate()){const s=JSON.stringify(row);bytes+=Buffer.byteLength(s);if(bytes>TEXT||rows.length>=200)return {rows,truncated:true};rows.push(row);}return {rows,truncated:false};}finally{db.close();}};
handlers.list_migrations=a=>{const dir=resolve(a.path||'migrations',false);if(!fs.existsSync(dir))return {files:[],exists:false};return {files:fs.readdirSync(dir,{withFileTypes:true}).filter(e=>e.isFile()).slice(0,200).map(e=>e.name),exists:true};};
handlers.migration_status=a=>({migrations:handlers.list_migrations(a),applied_status:'unknown; framework migration ledger not configured. Use db_query_readonly against your migration table.'});
