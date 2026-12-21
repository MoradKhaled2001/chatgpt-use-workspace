const {test}=require('node:test');const assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),cp=require('node:child_process'),readline=require('node:readline'),crypto=require('node:crypto');
const moduleDir=path.join(__dirname,'../src/tools/extended');
const source=['core','files','dev','project','android','desktop','browser','visual','audio','integrations','lsp','utilities'].map(n=>fs.readFileSync(path.join(moduleDir,n+'.js'),'utf8')).join('\n');
function desktopFixture(){return `
Object.defineProperty(process,'platform',{value:'win32'});
available=n=>n;
let foreground='42',waitFailure=false,failedFocus=false,figmaWindows=[];
handlers.fixture_desktop=a=>{foreground=a.foreground||'42';waitFailure=!!a.waitFailure;failedFocus=!!a.failedFocus;figmaWindows=a.windows||[];return {};};
checked=async(program,args)=>{
 if(program==='powershell'||program==='pwsh'){
   const q=JSON.parse(Buffer.from(args[args.length-1],'base64').toString());
   if(q.pointer)fs.writeFileSync(path.join(root,'input-marker'),q.action);
   return Buffer.from(JSON.stringify({hwnd:foreground,process:'Figma',title:'Design',pid:123,bounds:{left:0,top:0,right:800,bottom:600},monitors:[{left:0,top:0,right:1920,bottom:1080}]}));
 }
 if(program!=='winapp')throw Error('unexpected backend');
 if(args[1]==='list-windows')return Buffer.from(args.includes('-w')?'[{"hwnd":"42","processName":"Figma","title":"Design"}]':JSON.stringify(figmaWindows));
 if(args[1]==='wait-for')return Buffer.from(JSON.stringify({success:!waitFailure}));
 if(args[1]==='inspect')return Buffer.from(JSON.stringify({name:args[2]==='Delete'?'Delete':'Save',controlType:'Button'}));
 if(args[1]==='screenshot'){fs.writeFileSync(args[args.indexOf('--output')+1],Buffer.from('fixture capture bytes'));return Buffer.from('{}');}
 if(args[1]==='focus')foreground=failedFocus?'43':'42';
 fs.writeFileSync(path.join(root,'input-marker'),args[1]);return Buffer.from('{"success":true}');
};
run=async()=>{throw Error('real input backend forbidden in fixture');};
`;}
test('desktop rejects unsafe targets, focus drift, risky actions and system keys',()=>fixture(async({call,good})=>{
 for(const a of [{hwnd:'bogus'},{app:'Figma',hwnd:'42'},{}])assert.equal((await call('computer_click',{...a,selector:'Save'})).ok,false);
 assert.equal((await call('computer_click',{hwnd:'42',selector:'Delete'})).ok,false);
 const saved=await good('computer_click',{hwnd:'42',selector:'Save'});assert.equal(saved.observation.name,'Save');
 await good('computer_click',{hwnd:'42',selector:'Delete',confirm:true});
 await good('fixture_desktop',{foreground:'43'});
 assert.equal((await call('computer_click',{hwnd:'42',selector:'Save'})).ok,false);
 assert.equal((await call('computer_pointer',{expected_hwnd:'42',x:10,y:10,confirm:true})).ok,false);
 await good('fixture_desktop',{});
 for(const keys of ['Alt+F4','Win+R','^%{DELETE}'])assert.equal((await call('computer_send_keys',{hwnd:'42',keys,verbatim:false})).ok,false);
},desktopFixture));
test('desktop pointer rejects out-of-window points and requires a fallback justification before input',()=>fixture(async({call,good,root})=>{
 const a={expected_hwnd:'42',x:10,y:10,confirm:true,fallback_reason:'inaccessible canvas'};
 for(const extra of [{x:800},{x:0.5},{y:-1},{x2:900,action:'drag',y2:1},{expected_title:'Different'},{expected_process:'Other'},{fallback_reason:''},{confirm:false},{action:'unknown'}]){
   assert.equal((await call('computer_pointer',{...a,...extra})).ok,false);assert.equal(fs.existsSync(path.join(root,'input-marker')),false);
 }
 const moved=await good('computer_pointer',a);assert.equal(moved.outcome_verified,false);assert.equal(fs.readFileSync(path.join(root,'input-marker'),'utf8'),'move');
 const verified=await good('computer_pointer',{...a,verify_selector:'Saved'});assert.equal(verified.outcome_verified,true);
},desktopFixture));
test('desktop focus failure stops typing and unsafe keyboard opt-in needs confirmation',()=>fixture(async({call,good,root})=>{
 assert.equal((await call('computer_send_keys',{hwnd:'42',keys:'command\n',verbatim:true})).ok,false);
 assert.equal(fs.existsSync(path.join(root,'input-marker')),false);
 await good('fixture_desktop',{failedFocus:true});
 assert.equal((await call('computer_send_keys',{hwnd:'42',selector:'Save',keys:'hello',verbatim:true})).ok,false);
 assert.equal(fs.readFileSync(path.join(root,'input-marker'),'utf8'),'focus');
 await good('fixture_desktop',{});
 assert.equal((await call('computer_send_keys',{hwnd:'42',keys:'hello',verbatim:true,allow_system_keys:true})).ok,false);
 await good('computer_send_keys',{hwnd:'42',keys:'hello',verbatim:true});
 assert.equal(fs.readFileSync(path.join(root,'input-marker'),'utf8'),'send-keys');
},desktopFixture));
test('desktop verification failure is not success and Figma absence is truthful',()=>fixture(async({good,call})=>{
 await good('fixture_desktop',{waitFailure:true});
 assert.equal((await call('computer_verify',{hwnd:'42',selector:'Saved'})).ok,false);
 assert.equal((await good('figma_computer_status')).ready,false);
},desktopFixture));
test('desktop Figma observation pins one window and refuses ambiguous windows',()=>fixture(async({good,call,root})=>{
 const windows=[{hwnd:'42',processName:'Figma',title:'Design'}];
 await good('fixture_desktop',{windows:[...windows,{hwnd:'43',processName:'Figma',title:'Other'}]});
 assert.equal((await call('figma_observe',{path:'figma.png'})).ok,false);
 assert.equal(fs.existsSync(path.join(root,'figma.png')),false);
 await good('fixture_desktop',{windows});
 const result=await good('figma_observe',{path:'figma.png'});
 assert.deepEqual(result.screenshot.target,['-w','42']);assert.equal(result.screenshot.local_only,true);
},desktopFixture));
test('desktop observation publishes local capture without overwrite and safe mode cannot spawn',()=>fixture(async({good,call,root})=>{
 const result=await good('computer_observe',{hwnd:'42',path:'captures/first.png'});
 assert.equal(result.semantic.name,'Save');assert.ok(result.screenshot.file.size>0);
 assert.equal((await call('computer_observe',{hwnd:'42',path:'captures/first.png'})).ok,false);
 assert.equal(fs.readFileSync(path.join(root,'captures/first.png'),'utf8'),'fixture capture bytes');
 for(const name of ['computer_click','computer_pointer','computer_send_keys','computer_focus','computer_touch','computer_pen','computer_record'])assert.equal((await call(name,{hwnd:'42',selector:'Save',keys:'abc',x:1,y:1,path:'x.mp4'},'safe')).ok,false);
},desktopFixture));
async function fixture(fn,setup=()=> ''){
  const dir=fs.mkdtempSync(path.join(os.tmpdir(),'coding-tools-test-')),root=path.join(dir,'workspace'),external=path.join(dir,'allowed');fs.mkdirSync(root);fs.mkdirSync(external);
  fs.mkdirSync(path.join(dir,'home'));
  const script=path.join(dir,'worker.cjs');fs.writeFileSync(script,source+'\n'+setup(dir,root));
  const child=cp.spawn(process.execPath,[script],{stdio:['pipe','pipe','pipe'],windowsHide:true,env:{...process.env,HOME:path.join(dir,'home'),USERPROFILE:path.join(dir,'home')}});const replies=[],waiting=[];let errors='';child.stderr.on('data',b=>errors+=b);
  readline.createInterface({input:child.stdout}).on('line',l=>{const v=JSON.parse(l);if(waiting.length)waiting.shift()(v);else replies.push(v);});
  const call=(name,input={},permission='trusted')=>new Promise((ok,no)=>{const timer=setTimeout(()=>no(new Error('worker timeout '+errors)),10000);const receive=v=>{clearTimeout(timer);ok(v);};if(replies.length)receive(replies.shift());else waiting.push(receive);child.stdin.write(JSON.stringify({root:path.toNamespacedPath(root),roots:[path.toNamespacedPath(external)],permission,name,input})+'\n');});
  const good=async(name,args,permission)=>{const v=await call(name,args,permission);assert.equal(v.ok,true,JSON.stringify(v));return v.result;};
  try{await fn({root,external,dir,call,good,child});}finally{child.stdin.end();await new Promise(r=>{if(child.exitCode!==null)return r();child.once('exit',r);setTimeout(()=>child.kill(),2000).unref();});fs.rmSync(dir,{recursive:true,force:true});}
}
test('binary upload validates offsets, checksum, no overwrite, export cursors and revocation',()=>fixture(async({root,good,call})=>{
  const bytes=crypto.randomBytes(250000),hash=crypto.createHash('sha256').update(bytes).digest('hex');const u=await good('begin_upload',{path:'build/app.apk',size:bytes.length,sha256:hash});
  assert.equal((await call('upload_chunk',{upload_id:u.upload_id,offset:1,data_base64:'YQ=='})).ok,false);
  for(let n=0;n<bytes.length;n+=180000)await good('upload_chunk',{upload_id:u.upload_id,offset:n,data_base64:bytes.subarray(n,n+180000).toString('base64')});
  const info=await good('finish_upload',{upload_id:u.upload_id});assert.equal(info.sha256,hash);assert.deepEqual(fs.readFileSync(path.join(root,'build/app.apk')),bytes);
  assert.equal((await call('begin_upload',{path:'build/app.apk',size:0})).ok,false);
  const s=await good('share_file',{path:'build/app.apk'});let offset=0,result=[];while(offset<bytes.length){const b=await good('read_shared_file',{handle:s.handle,offset,max_bytes:100000});result.push(Buffer.from(b.data_base64,'base64'));offset=b.next_offset;}
  assert.deepEqual(Buffer.concat(result),bytes);await good('revoke_shared_file',{handle:s.handle});assert.equal((await call('read_shared_file',{handle:s.handle})).ok,false);
}));
test('failed checksum discards upload and cancellation never publishes',()=>fixture(async({root,good,call})=>{
  const u=await good('begin_upload',{path:'x',size:1,sha256:'0'.repeat(64)});await good('upload_chunk',{upload_id:u.upload_id,offset:0,data_base64:'YQ=='});assert.equal((await call('finish_upload',{upload_id:u.upload_id})).ok,false);assert.equal(fs.existsSync(path.join(root,'x')),false);assert.equal((await call('finish_upload',{upload_id:u.upload_id})).ok,false);
  const v=await good('begin_upload',{path:'x',size:2});assert.equal((await call('finish_upload',{upload_id:v.upload_id})).ok,false);await good('cancel_upload',{upload_id:v.upload_id});assert.equal(fs.existsSync(path.join(root,'x')),false);
}));
test('multi-root sandbox rejects traversal, Git, ADS, reserved names and symlinks',()=>fixture(async({root,external,dir,good,call})=>{
  fs.writeFileSync(path.join(external,'yes.txt'),'yes');assert.equal((await good('file_info',{path:path.join(external,'yes.txt')})).inside_workspace,false);
  for(const p of ['../outside','.git/config','.GIT/config','x/../../escape','NUL.txt','a:stream','a.','a ',path.join(dir,'no.txt')])assert.equal((await call('file_info',{path:p})).ok,false,p);
  fs.symlinkSync(external,path.join(root,'link'),process.platform==='win32'?'junction':'dir');assert.equal((await call('file_info',{path:'link/yes.txt'})).ok,false);
  const copy=await good('copy_file',{source:path.join(external,'yes.txt'),destination:'copy.txt'});assert.equal(copy.size,3);await good('move_file',{source:'copy.txt',destination:'moved.txt'});assert.equal(fs.existsSync(path.join(root,'copy.txt')),false);
}));
test('share snapshot survives source changes and enforces expiration',()=>fixture(async({root,good,call})=>{
  fs.writeFileSync(path.join(root,'f'),'abc');const s=await good('share_file',{path:'f'});fs.writeFileSync(path.join(root,'f'),'xyz');assert.equal((await good('read_shared_file',{handle:s.handle})).data_base64,'YWJj');
  const e=await good('share_file',{path:'f',ttl_seconds:1});await new Promise(r=>setTimeout(r,1100));assert.equal((await call('read_shared_file',{handle:e.handle})).ok,false);
}));
test('archive roundtrip and atomic preflight preserves existing data',()=>fixture(async({root,good,call})=>{
  fs.writeFileSync(path.join(root,'a.txt'),'hello');fs.writeFileSync(path.join(root,'b.txt'),'world');await good('zip_paths',{paths:['a.txt','b.txt'],path:'a.zip'});await good('unzip_archive',{path:'a.zip',destination:'out'});assert.equal(fs.readFileSync(path.join(root,'out/a.txt'),'utf8'),'hello');
  fs.mkdirSync(path.join(root,'existing'));fs.writeFileSync(path.join(root,'existing/b.txt'),'human');assert.equal((await call('unzip_archive',{path:'a.zip',destination:'existing'})).ok,false);assert.equal(fs.existsSync(path.join(root,'existing/a.txt')),false);
  const zip=fs.readFileSync(path.join(root,'a.zip'));const corrupted=Buffer.from(zip);corrupted[35]^=255;fs.writeFileSync(path.join(root,'bad.zip'),corrupted);assert.equal((await call('unzip_archive',{path:'bad.zip',destination:'bad'})).ok,false);
}));
test('archive rejects traversal before writing',()=>fixture(async({root,good,call})=>{
  fs.writeFileSync(path.join(root,'aaa.txt'),'hello');await good('zip_paths',{paths:['aaa.txt'],path:'a.zip'});const zip=fs.readFileSync(path.join(root,'a.zip'));for(let i=0;i<zip.length-7;i++)if(zip.subarray(i,i+7).toString()==='aaa.txt')zip.write('../evil',i);fs.writeFileSync(path.join(root,'bad.zip'),zip);assert.equal((await call('unzip_archive',{path:'bad.zip',destination:'out'})).ok,false);assert.equal(fs.existsSync(path.join(root,'evil')),false);
}));
test('environment audit returns names only and handles CRLF',()=>fixture(async({root,good})=>{
  fs.writeFileSync(path.join(root,'.env'),'API_KEY=supersecret\r\nexport PORT=3000\r\n');const r=await good('env_audit');assert.deepEqual(r.files[0].names,['API_KEY','PORT']);assert.equal(JSON.stringify(r).includes('supersecret'),false);
}));
test('watcher and log cursor lifecycle',()=>fixture(async({root,good,call})=>{
  const w=await good('watch_files',{paths:['new.txt']});fs.writeFileSync(path.join(root,'new.txt'),'hello\n');assert.equal((await good('read_watch',{watch_id:w.watch_id})).changes[0].change,'created');assert.equal((await good('read_watch',{watch_id:w.watch_id})).changes.length,0);await good('stop_watch',{watch_id:w.watch_id});assert.equal((await call('read_watch',{watch_id:w.watch_id})).ok,false);
  const r=await good('watch_logs',{path:'new.txt',max_bytes:3});assert.equal(r.text,'hel');assert.equal(r.next_offset,3);fs.writeFileSync(path.join(root,'new.txt'),'x');assert.equal((await good('watch_logs',{path:'new.txt',offset:r.next_offset})).rotated,true);
}));
test('command plans and Rust diagnostic parsing report actual state',()=>fixture(async({root,good,call})=>{
  fs.writeFileSync(path.join(root,'Cargo.toml'),'[package]\nname="fixture"');const p=await good('run_tests',{pattern:'unit'});assert.deepEqual(p.argv,['cargo','test','--offline','unit']);assert.deepEqual((await good('rerun_failed_tests')).argv,p.argv);
  assert.equal((await call('run_tests',{},'safe')).ok,false);
  const r=await good('read_workflow',{process_result:{running:false,exit_code:1,stdout:'test x ... FAILED\n'+JSON.stringify({reason:'compiler-message',message:{message:'bad',level:'error',spans:[{is_primary:true,file_name:'src/a.rs',line_start:9}]}})}});assert.equal(r.success,false);assert.equal(r.diagnostics.length,2);assert.equal(r.diagnostics[1].line,9);
}));
test('Node build plans explicitly use Windows command wrappers',()=>fixture(async({root,good})=>{
  fs.writeFileSync(path.join(root,'package.json'),JSON.stringify({scripts:{build:'node build.cjs',test:'node test.cjs'}}));
  assert.equal((await good('build_project')).argv[0],process.platform==='win32'?'npm.cmd':'npm');
}));
test('ADB validation happens without contacting a device',()=>fixture(async({call})=>{
  for(const [name,a] of [['install_apk',{path:'../no.apk'}],['launch_app',{package:'x;evil'}],['tap',{x:-1,y:0}],['type_text',{text:'$(evil)'}],['push_file_to_device',{path:'../no',remote:'/etc/passwd'}],['clear_app_data',{package:'a.b'}]])assert.equal((await call(name,a)).ok,false,name);
}));
test('LSP status is truthful and unsupported backend fails',()=>fixture(async({good,call})=>{
  const r=await good('code_intelligence_status');assert.equal(r.backends.length,3);assert.equal((await call('workspace_symbols',{backend:'invented'})).ok,false);assert.equal((await call('go_to_definition',{path:'a.rs'},'safe')).ok,false);
}));
test('browser rejects external and credential URLs before loading backend',()=>fixture(async({call,good})=>{
  for(const url of ['https://chatgpt.com','file:///etc/passwd','http://localhost:3000','http://user:pass@127.0.0.1/','http://169.254.169.254'])assert.equal((await call('open_page',{url})).ok,false);
  assert.equal((await call('navigate',{page_id:'missing',url:'http://127.0.0.1'})).ok,false);assert.deepEqual((await good('list_pages')).pages,[]);
}));
test('HTTP controlled loopback API, limits, download and redirects',()=>fixture(async({root,call,good})=>{
  const http=require('node:http');const server=http.createServer((req,res)=>{if(req.url==='/redirect'){res.writeHead(302,{Location:'https://chatgpt.com'});res.end();}else if(req.url==='/large')res.end('x'.repeat(2000));else{res.setHeader('set-cookie','secret');res.end('fixture');}});await new Promise(r=>server.listen(0,'127.0.0.1',r));const url='http://127.0.0.1:'+server.address().port;
  try{const r=await good('http_request',{url});assert.equal(r.body,'fixture');assert.equal(r.headers['set-cookie'],undefined);await good('import_file_from_url',{url,path:'download.txt'});assert.equal(fs.readFileSync(path.join(root,'download.txt'),'utf8'),'fixture');assert.equal((await call('http_request',{url:url+'/large',max_bytes:10})).ok,false);assert.equal((await call('http_request',{url:url+'/redirect'})).ok,false);assert.equal((await call('http_request',{url},'safe')).ok,false);}finally{server.closeAllConnections();await new Promise(r=>server.close(r));}
}));
test('SQLite queries are bounded and mutation is rejected',()=>fixture(async({root,good,call})=>{
  const {DatabaseSync}=require('node:sqlite');const db=new DatabaseSync(path.join(root,'db.sqlite'));db.exec('CREATE TABLE things(id INTEGER); INSERT INTO things VALUES(1),(2)');db.close();assert.equal((await good('db_schema',{path:'db.sqlite'})).objects[0].name,'things');assert.equal((await good('db_query_readonly',{path:'db.sqlite',sql:'SELECT * FROM things'})).rows.length,2);assert.equal((await call('db_query_readonly',{path:'db.sqlite',sql:'DELETE FROM things'})).ok,false);
}));
test('task state persists across worker restart and is workspace scoped',()=>fixture(async({root,dir,good,call})=>{
  await good('save_task_state',{task_id:'task_1',context:{next:'tests',done:['patch']}});assert.equal((await good('load_task_state',{task_id:'task_1'})).context.next,'tests');assert.equal((await good('list_saved_tasks')).tasks[0].task_id,'task_1');assert.equal((await call('save_task_state',{task_id:'../escape',context:{}})).ok,false);
  const taskBase=path.join(dir,'home','.chatgpt-use','tasks');assert.equal(fs.readdirSync(taskBase).length,1);assert.equal(fs.existsSync(path.join(root,'.chatgpt-use')),false);
  const another=cp.spawnSync(process.execPath,[path.join(dir,'worker.cjs')],{input:JSON.stringify({root,roots:[],permission:'trusted',name:'load_task_state',input:{task_id:'task_1'}})+'\n',encoding:'utf8',timeout:5000,windowsHide:true,env:{...process.env,HOME:path.join(dir,'home'),USERPROFILE:path.join(dir,'home')}});
  assert.equal(another.status,0,another.stderr);assert.equal(JSON.parse(another.stdout).result.context.next,'tests');
}));
test('real framed LSP exchange with a fixture backend',()=>fixture(async({root,good})=>{
  fs.writeFileSync(path.join(root,'a.rs'),'fn main() {}');const r=await good('hover_info',{path:'a.rs',line:0,character:4});assert.equal(r.result.contents.value,'fixture semantic result');
},(dir)=>{
  const mock=path.join(dir,'mock-lsp.cjs');fs.writeFileSync(mock,`let b=Buffer.alloc(0);process.stdin.on('data',c=>{b=Buffer.concat([b,c]);while(true){let h=b.indexOf('\\r\\n\\r\\n');if(h<0)return;let n=+b.subarray(0,h).toString().match(/Content-Length: (\\d+)/)[1];if(b.length<h+4+n)return;let q=JSON.parse(b.subarray(h+4,h+4+n));b=b.subarray(h+4+n);if(q.id!==undefined){let result=q.method==='initialize'?{capabilities:{hoverProvider:true}}:{contents:{kind:'plaintext',value:'fixture semantic result'}};let s=JSON.stringify({jsonrpc:'2.0',id:q.id,result});process.stdout.write('Content-Length: '+Buffer.byteLength(s)+'\\r\\n\\r\\n'+s);}}});`);
  return `lspBackends.rust.program=process.execPath;lspBackends.rust.args=[${JSON.stringify(mock)}];`;
}));
test('ADB command construction and UI hierarchy fixture',()=>fixture(async({good})=>{
  const devices=await good('adb_devices');assert.equal(devices.devices[0].serial,'emulator-5554');assert.equal(devices.devices[1].status,'unauthorized');
  const tap=await good('tap',{device:'emulator-5554',x:4,y:8});assert.deepEqual(JSON.parse(tap.output),['-s','emulator-5554','shell','input','tap','4','8']);
  const el=await good('find_element',{by:'text',value:'Save & close'});assert.equal(el.elements.length,1);assert.equal(el.elements[0]['resource-id'],'app:id/save');
},()=>`checked=async(program,args)=>{if(program!=='adb')throw Error('unexpected backend');if(args[0]==='devices')return Buffer.from('List of devices attached\\nemulator-5554 device product:test\\nserial unauthorized\\n');if(args.includes('uiautomator'))return Buffer.from('<hierarchy><node text="Save &amp; close" resource-id="app:id/save" bounds="[0,0][20,20]" /></hierarchy>');return Buffer.from(JSON.stringify(args));};`));
test('browser session lifecycle with mocked isolated Playwright',()=>fixture(async({good,call})=>{
  const p=await good('open_page',{url:'http://127.0.0.1:3000'});assert.equal((await good('list_pages')).pages.length,1);await good('navigate',{page_id:p.page_id,url:'http://127.0.0.1:3001'});await good('click_element',{page_id:p.page_id,selector:'#save'});await good('type_into',{page_id:p.page_id,selector:'#name',text:'value'});await good('close_page',{page_id:p.page_id});assert.equal((await good('list_pages')).pages.length,0);assert.equal((await call('click_element',{page_id:p.page_id,selector:'#save'})).ok,false);
},()=>`optional=()=>({chromium:{launch:async()=>({close:async()=>{},newContext:async()=>{let url='';return {route:async()=>{},routeWebSocket:async()=>{},close:async()=>{},newPage:async()=>({setDefaultTimeout:()=>{},on:()=>{},goto:async u=>{url=u;},url:()=>url,title:async()=>'fixture',locator:()=>({click:async()=>{},fill:async()=>{},waitFor:async()=>{}})})};}})}});`));
test('optional image backend performs a fixture conversion when installed',()=>fixture(async({root,good,call})=>{
  function chunk(type,b){const name=Buffer.from(type),data=Buffer.concat([name,b]);let c=0xffffffff;for(const n of data){c^=n;for(let i=0;i<8;i++)c=(c>>>1)^((c&1)?0xedb88320:0);}const len=Buffer.alloc(4),crc=Buffer.alloc(4);len.writeUInt32BE(b.length);crc.writeUInt32BE((c^0xffffffff)>>>0);return Buffer.concat([len,data,crc]);}
  const ihdr=Buffer.alloc(13);ihdr.writeUInt32BE(1,0);ihdr.writeUInt32BE(1,4);ihdr[8]=8;ihdr[9]=6;
  fs.writeFileSync(path.join(root,'one.png'),Buffer.concat([Buffer.from([137,80,78,71,13,10,26,10]),chunk('IHDR',ihdr),chunk('IDAT',require('node:zlib').deflateSync(Buffer.from([0,255,0,0,255]))),chunk('IEND',Buffer.alloc(0))]));
  const r=await call('image_convert',{source:'one.png',path:'one.webp'});
  if(!r.ok){assert.match(r.error,/unavailable/);return;}
  assert.equal(r.result.mime,'image/webp');assert.ok(r.result.size>0);
}));

 test('high-level chunked imports reuse upload lifecycle',()=>fixture(async({root,good,call})=>{
  const bytes=Buffer.from('incoming attachment');const checksum=crypto.createHash('sha256').update(bytes).digest('hex');
  const u=await good('import_chat_file',{destination:'incoming/a.txt',size:bytes.length,sha256:checksum});assert.equal(u.mode,'chunked');
  await good('upload_chunk',{upload_id:u.upload_id,offset:0,data_base64:bytes.toString('base64')});await good('finish_upload',{upload_id:u.upload_id});assert.deepEqual(fs.readFileSync(path.join(root,'incoming/a.txt')),bytes);
  assert.equal((await call('import_chat_file',{destination:'incoming/a.txt',size:0})).ok,false);
  const v=await good('transfer_file',{direction:'to_pc',destination:'cancel.txt',size:4});await good('cancel_upload',{upload_id:v.upload_id});assert.equal(fs.existsSync(path.join(root,'cancel.txt')),false);
  for(const source_url of ['file:///tmp/file','https://unapproved.example/file'])assert.equal((await call('import_chat_file',{destination:'bad',source_url})).ok,false);
}));
test('high-level URL import uses exact grants, rejects redirects/checksums and preserves destinations',()=>fixture(async({root,good,call})=>{
  const config=await good('fixture_import_server');
  const ok=await good('import_chat_file',{source_url:config.url,destination:'incoming.txt',sha256:crypto.createHash('sha256').update('hello').digest('hex')});assert.equal(ok.size,5);
  assert.equal((await call('import_chat_file',{source_url:config.url,destination:'incoming.txt'})).ok,false);
  assert.equal((await call('import_chat_file',{source_url:config.url,destination:'wrong.txt',sha256:'0'.repeat(64)})).ok,false);assert.equal(fs.existsSync(path.join(root,'wrong.txt')),false);
  assert.equal((await call('import_chat_file',{source_url:config.redirect,destination:'redirect.txt'})).ok,false);
  assert.equal((await call('import_chat_file',{source_url:config.url,destination:'safe.txt'},'safe')).ok,false);
  assert.equal((await call('import_chat_file',{source_url:config.url+'?unapproved',destination:'no.txt'})).ok,false);
  await good('fixture_import_close');
},()=>`let importServer;handlers.fixture_import_server=async()=>{importServer=require('node:http').createServer((q,s)=>{if(q.url==='/redirect'){s.writeHead(302,{location:'/file'});s.end();}else{s.writeHead(200,{'content-length':'5'});s.end('hello');}});await new Promise(r=>importServer.listen(0,'127.0.0.1',r));const url='http://127.0.0.1:'+importServer.address().port;importUrls=JSON.stringify([url+'/file',url+'/redirect']);return {url:url+'/file',redirect:url+'/redirect'};};handlers.fixture_import_close=()=>{importServer.close();return {};};`));

test('project detection, tool groups and license classification are bounded',()=>fixture(async({root,good})=>{
  fs.mkdirSync(path.join(root,'Assets'));fs.mkdirSync(path.join(root,'ProjectSettings'));fs.mkdirSync(path.join(root,'Packages'));fs.writeFileSync(path.join(root,'Packages/manifest.json'),'{}');
  const c=await good('get_project_context');assert.ok(c.detected_project_types.includes('unity'));assert.equal(c.tool_groups.unity.enabled,true);
  const lic=await good('classify_asset_license',{license:'MIT'});assert.equal(lic.commercial_safe,true);
  const nc=await good('classify_asset_license',{license:'CC BY-NC 4.0'});assert.equal(nc.allowed_for_automatic_use,false);
  const doc=await good('dependency_doctor');assert.ok(Array.isArray(doc.dependencies));
}));

test('procedural audio writes a valid local WAV without third-party assets',()=>fixture(async({root,good})=>{
  const r=await good('generate_procedural_sfx',{kind:'click',path:'.chatgpt-use/test-click.wav',duration_seconds:0.05});
  const b=fs.readFileSync(path.join(root,'.chatgpt-use/test-click.wav'));assert.equal(b.subarray(0,4).toString(),'RIFF');assert.equal(b.subarray(8,12).toString(),'WAVE');assert.equal(r.license,'locally generated');
}));
