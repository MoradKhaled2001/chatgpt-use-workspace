function manifest(name){const p=resolve(name,false);if(!fs.existsSync(p))return null;try{return JSON.parse(read(p,1024*1024));}catch(e){return {parse_error:e.message};}}
const packageCommand=name=>process.platform==='win32'?name+'.cmd':name;
function targets(){
  const out=[];if(fs.existsSync(resolve('Cargo.toml',false)))out.push({kind:'rust',build:['cargo','build','--offline','--message-format=json'],test:['cargo','test','--offline'],diagnostics:['cargo','check','--offline','--message-format=json']});
  const pkg=manifest('package.json');if(pkg){const manager=fs.existsSync(resolve('pnpm-lock.yaml',false))?'pnpm':fs.existsSync(resolve('yarn.lock',false))?'yarn':'npm',exe=packageCommand(manager);out.push({kind:pkg.dependencies?.['react-native']?'react-native':'node',manager,scripts:pkg.scripts||{},build:pkg.scripts?.build?[exe,'run','build']:null,test:pkg.scripts?.test?[exe,'test']:null,diagnostics:pkg.scripts?.typecheck?[exe,'run','typecheck']:pkg.scripts?.lint?[exe,'run','lint']:null});}
  for(const dir of ['android/',''])if(fs.existsSync(resolve(dir+'gradlew',false))||fs.existsSync(resolve(dir+'gradlew.bat',false)))out.push({kind:'android',cwd:dir||'.',build:[process.platform==='win32'?'.\\gradlew.bat':'./gradlew','assembleDebug'],test:[process.platform==='win32'?'.\\gradlew.bat':'./gradlew','test'],diagnostics:[process.platform==='win32'?'.\\gradlew.bat':'./gradlew','lint']});
  return out;
}
handlers.detect_build_targets=()=>({targets:targets()});
let lastTest=null;
for(const name of ['build_project','run_tests','project_diagnostics'])handlers[name]=a=>{
  trusted();const all=targets(),t=a.target?all.find(t=>t.kind===a.target):all[0];if(!t)fail('no supported target; use start_process with an explicit command');
  const key=name==='build_project'?'build':name==='run_tests'?'test':'diagnostics';const argv=t[key]?.slice();if(!argv)fail(`no ${key} command detected; configure a package script or use start_process`);
  if(a.pattern){if(key!=='test')fail('pattern applies to tests only');if(t.kind==='rust')argv.push(str(a,'pattern'));else fail('automatic pattern selection supported for Rust; use explicit runner arguments for other projects');}
  const plan={argv,cwd:t.cwd||'.',label:name,output:'Poll read_workflow with process_id to obtain exit status and parsed diagnostic hints; a started process is not success.'};if(key==='test')lastTest=plan;return plan;
};
handlers.rerun_failed_tests=()=>{trusted();if(!lastTest)fail('no test invocation in this session');return {...lastTest,note:'Replays the last test selection, including passing tests; individual failure extraction is runner dependent.'};};
handlers.read_workflow=a=>{
  const r=a.process_result||{},text=(r.stdout||'')+'\n'+(r.stderr||'');const diagnostics=[],artifacts=[];
  for(const line of text.split(/\r?\n/)){
    try{const j=JSON.parse(line);if(j.reason==='compiler-artifact'){for(const f of (j.filenames||[]).slice(0,20)){try{const p=resolve(f);if(fs.existsSync(p)&&artifacts.length<100){artifacts.push(p);record(p,'build');}}catch{}}}if(j.reason==='compiler-message'){const m=j.message,s=m.spans?.find(s=>s.is_primary)||{};diagnostics.push({file:s.file_name,line:s.line_start,severity:m.level,source:'rustc',message:m.message});continue;}}catch{}
    const m=line.match(/^(.+?)\((\d+),(\d+)\):\s*(error|warning)\s*(.*)$/)||line.match(/^(.+?):(\d+):(\d+):?\s*(error|warning)[:\s]*(.*)$/);
    if(m)diagnostics.push({file:m[1],line:+m[2],column:+m[3],severity:m[4],message:m[5],source:'compiler'});
    if(/^test .+ \.\.\. FAILED$/.test(line))diagnostics.push({severity:'error',source:'test',message:line});
    if(diagnostics.length>=200)break;
  }
  return {...r,diagnostics,artifacts,parsing_note:'Incremental best effort: lines split between chunks may not parse; raw output remains available. Artifact parsing currently recognizes Cargo JSON only.',success:r.running===false&&r.exit_code===0};
};
handlers.dependency_info=()=>{const p=manifest('package.json');return {targets:targets().map(t=>t.kind),package_managers:['npm','pnpm','yarn','cargo','gradle'].map(p=>({name:p,executable:available(p)})),lockfiles:['package-lock.json','pnpm-lock.yaml','yarn.lock','Cargo.lock','android/gradle.lockfile'].filter(p=>fs.existsSync(resolve(p,false))),dependencies:p?.dependencies||{},devDependencies:p?.devDependencies||{},parse_error:p?.parse_error};};
handlers.check_outdated_dependencies=()=>{trusted();if(!manifest('package.json'))fail('outdated checks currently support npm projects');return {argv:[packageCommand('npm'),'outdated','--json'],cwd:'.',label:'outdated dependencies',note:'npm returns nonzero when outdated packages exist; this command accesses the configured package registry.'};};
handlers.explain_dependency_conflicts=()=>{trusted();if(!manifest('package.json'))fail('dependency tree checks currently support npm projects');return {argv:[packageCommand('npm'),'ls','--json'],cwd:'.',label:'dependency consistency',note:'Review npm missing/invalid/peer dependency errors; this is evidence, not an automatic repair.'};};
handlers.env_audit=()=>{
  const entries=[];for(const f of ['.env','.env.local','.env.example','.env.development']){const p=resolve(f,false);if(!fs.existsSync(p))continue;const names=[];for(const line of read(p,262144).toString('utf8').split(/\r?\n/)){const m=line.match(/^\s*(?:export\s+)?([A-Za-z_][A-Za-z_0-9]*)\s*=/);if(m)names.push(m[1]);}entries.push({path:f,names:[...new Set(names)]});}return {files:entries,values_redacted:true};
};
handlers.check_required_env=a=>{if(!Array.isArray(a.names)||a.names.length>200||a.names.some(n=>typeof n!=='string'||!/^[A-Za-z_][A-Za-z_0-9]*$/.test(n)))fail('names must be at most 200 environment variable names');return {variables:a.names.map(name=>({name,present:Object.hasOwn(process.env,name),nonempty:!!process.env[name]})),values_redacted:true};};
function taskDir(){const home=canonical(os.homedir()),dir=path.join(home,'.chatgpt-use','tasks',sha(Buffer.from(root)));if(within(root,dir))fail('task storage must be outside workspace');let p=home;for(const s of path.relative(home,dir).split(path.sep)){p=path.join(p,s);if(fs.existsSync(p)&&fs.lstatSync(p).isSymbolicLink())fail('symlink in task storage');fs.mkdirSync(p,{recursive:true,mode:0o700});}return dir;}
function taskName(a){const n=str(a,'task_id');if(!/^[A-Za-z0-9_-]{1,80}$/.test(n))fail('invalid task_id');return n;}
handlers.save_task_state=a=>{const n=taskName(a),body=JSON.stringify({task_id:n,workspace:root,saved:new Date().toISOString(),context:a.context});if(Buffer.byteLength(body)>TEXT)fail('task state exceeds 64 KiB');const dir=taskDir(),tmp=path.join(dir,id());if(!fs.existsSync(path.join(dir,n+'.json'))&&fs.readdirSync(dir).length>=200)fail('200 saved tasks reached; remove obsolete task files locally');fs.writeFileSync(tmp,body,{flag:'wx',mode:0o600});try{fs.renameSync(tmp,path.join(dir,n+'.json'));}finally{if(fs.existsSync(tmp))fs.unlinkSync(tmp);}return {task_id:n,saved:true};};
handlers.load_task_state=a=>{const p=path.join(taskDir(),taskName(a)+'.json');if(fs.lstatSync(p).isSymbolicLink())fail('symlink task rejected');return JSON.parse(read(p));};
handlers.list_saved_tasks=()=>{const dir=taskDir();return {tasks:fs.readdirSync(dir,{withFileTypes:true}).filter(e=>e.isFile()&&/^[A-Za-z0-9_-]{1,80}\.json$/.test(e.name)).slice(0,200).map(e=>({task_id:e.name.slice(0,-5),modified:fs.statSync(path.join(dir,e.name)).mtime.toISOString()}))};};
handlers.structured_diff_review=async()=>{
  const buf=await checked('git',['--no-pager','-c','core.fsmonitor=false','diff','--no-ext-diff','--no-textconv','--unified=0']);const text=buf.toString('utf8'),hints=[];
  const files=[...text.matchAll(/^diff --git a\/(.+) b\/(.+)$/gm)].map(m=>m[2]);
  for(const line of text.split(/\r?\n/))if(line.startsWith('+')&&!line.startsWith('+++')){if(/console\.log|debugger;|dbg!\(|TODO|FIXME/.test(line))hints.push({kind:'debug_or_followup',line:line.slice(0,300)});if(/[ \t]+$/.test(line))hints.push({kind:'trailing_whitespace',line:line.slice(0,300)});if(hints.length>=100)break;}
  if(files.length&&!files.some(f=>/test|spec/i.test(f)))hints.push({kind:'test_coverage',message:'No test-named files in unstaged diff; assess whether tests are needed.'});
  if(text.length>100000)hints.push({kind:'large_change',message:'Large diff; review in smaller sections.'});
  return {files:files.slice(0,200),hints,scope:'unstaged tracked diff only; use git_diff for staged changes and git_status for untracked files',certainty:'heuristic review hints, not verified defects'};
};
handlers.list_worktrees=async()=>({porcelain:(await checked('git',['worktree','list','--porcelain'])).toString('utf8').slice(0,TEXT)});
function branch(a){const b=str(a,'branch');if(!/^[A-Za-z0-9][A-Za-z0-9_/-]{0,150}$/.test(b)||b.includes('..')||b.includes('//')||b.endsWith('/'))fail('invalid conservative branch name');return b;}
handlers.create_branch=async a=>{trusted();return {output:(await checked('git',['-c','core.hooksPath='+os.devNull,'branch',branch(a)])).toString()};};
handlers.switch_branch=async a=>{trusted();return {output:(await checked('git',['-c','core.hooksPath='+os.devNull,'switch',branch(a)])).toString()};};
handlers.create_worktree=async a=>{trusted();const dest=resolve(str(a,'path'));if(fs.existsSync(dest))fail('worktree destination must not exist');return {output:(await checked('git',['-c','core.hooksPath='+os.devNull,'worktree','add','-b',branch(a),'--',dest])).toString(),path:dest};};
handlers.remove_worktree=async a=>{trusted();const p=resolve(str(a,'path'));if(p===root||roots.includes(p))fail('cannot remove workspace or root');if(a.confirm!==true)fail('confirm:true required; Git also refuses dirty worktrees');return {output:(await checked('git',['worktree','remove','--',p])).toString()};};
handlers.watch_files=a=>{
  const paths=a.paths;if(!Array.isArray(paths)||!paths.length||paths.length>100)fail('paths must contain 1..100 explicit files');
  if(watches.size>=32)fail('32 watchers active');const watch_id=id();const files=paths.map(p=>resolve(p));
  const snapshot=files.map(p=>{try{const s=fs.statSync(p);return `${s.size}:${s.mtimeMs}`;}catch{return null;}});
  watches.set(watch_id,{files,snapshot,expires:Date.now()+3600000});return {watch_id,mode:'poll with read_watch',expires_in_seconds:3600};
};
handlers.read_watch=a=>{const w=watches.get(str(a,'watch_id'));if(!w)fail('unknown or expired watch');const changes=[];w.files.forEach((p,i)=>{resolve(p);let next;try{const s=fs.statSync(p);next=`${s.size}:${s.mtimeMs}`;}catch{next=null;}if(next!==w.snapshot[i])changes.push({path:p,change:next===null?'removed':w.snapshot[i]===null?'created':'modified'});w.snapshot[i]=next;});return {changes};};
handlers.stop_watch=a=>({stopped:watches.delete(str(a,'watch_id'))});
handlers.watch_logs=a=>{const p=resolve(str(a,'path')),s=fs.statSync(p);if(!s.isFile())fail('regular log file required');let offset=num(a,'offset',0,0,Number.MAX_SAFE_INTEGER),rotated=offset>s.size;if(rotated)offset=0;const b=Buffer.alloc(Math.min(num(a,'max_bytes',TEXT,1,TEXT),s.size-offset)),fd=fs.openSync(p,'r');try{fs.readSync(fd,b,0,b.length,offset);}finally{fs.closeSync(fd);}return {text:b.toString('utf8'),next_offset:offset+b.length,rotated,encoding_note:'byte cursor; UTF-8 scalar at chunk boundary may be replaced'};};
handlers.resource_monitor=()=>({scope:'extension worker and host summary',worker_pid:process.pid,memory:process.memoryUsage(),system_free_bytes:os.freemem(),system_total_bytes:os.totalmem(),load_average:os.loadavg(),uptime_seconds:os.uptime()});
handlers.port_info=async a=>{const port=num(a,'port',undefined,1,65535);const net=require('node:net');return await new Promise(ok=>{const s=net.connect({host:'127.0.0.1',port});const finish=open=>{s.destroy();ok({host:'127.0.0.1',port,accepting_connections:open,ownership:'not inferred; only managed processes can be killed'});};s.setTimeout(500,()=>finish(false));s.once('connect',()=>finish(true));s.once('error',()=>finish(false));});};
handlers.list_open_project_ports=async a=>({ports:await Promise.all((a.ports||[3000,5173,8000,8080,8081]).slice(0,32).map(port=>handlers.port_info({port})))});
handlers.react_native_health_check=handlers.android_build_health_check=()=>{
  const p=manifest('package.json');const sdk=process.env.ANDROID_HOME||process.env.ANDROID_SDK_ROOT;
  return {executables:Object.fromEntries(['node','npm','pnpm','yarn','java','adb','gradle'].map(x=>[x,available(x)])),android_sdk:{configured:!!sdk,exists:!!sdk&&fs.existsSync(sdk)},java_home:{configured:!!process.env.JAVA_HOME},react_native:p?.dependencies?.['react-native']||null,targets:targets(),limitations:'Static health check; use adb_devices, port_info(8081), and build_project for observed device, Metro and compilation state. Native linking and iOS/Xcode are not verified.'};
};
