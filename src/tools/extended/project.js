(function(){
  const PROJECT_GROUPS=['core','git','unity','blender','browser','visual','audio','assets','android'];
  function pjJson(rel){try{const p=resolve(rel,false);return fs.existsSync(p)?JSON.parse(read(p,1024*1024)):null;}catch(e){return {__parse_error:String(e.message||e)};}}
  function pjExists(rel){try{return fs.existsSync(resolve(rel,false));}catch{return false;}}
  function pjWalkForExt(ext,max=2000,depth=3){
    const found=[];const base=root;const stack=[[base,0]];
    while(stack.length&&found.length<max){const [dir,d]=stack.pop();let es=[];try{es=fs.readdirSync(dir,{withFileTypes:true});}catch{continue;}
      for(const e of es){if(['.git','node_modules','Library','Temp','obj','build','dist','.chatgpt-use'].includes(e.name))continue;const p=path.join(dir,e.name);
        if(e.isDirectory()&&d<depth)stack.push([p,d+1]);else if(e.isFile()&&e.name.toLowerCase().endsWith(ext))found.push(path.relative(base,p));if(found.length>=max)break;
      }}
    return found;
  }
  function pjDetect(){
    const types=[],important=[],availableIntegrations=[];
    const unity=pjExists('Assets')&&pjExists('ProjectSettings')&&pjExists('Packages/manifest.json');
    const pkg=pjJson('package.json');const deps={...(pkg?.dependencies||{}),...(pkg?.devDependencies||{})};
    const react=!!deps.react||pjExists('vite.config.js')||pjExists('vite.config.ts')||pjExists('vite.config.mjs');
    const three=!!deps.three||!!deps['@react-three/fiber']||!!deps['@react-three/drei'];
    const flutter=pjExists('pubspec.yaml');const blender=pjWalkForExt('.blend',1,2).length>0;
    if(unity)types.push('unity');if(react)types.push('react');if(three)types.push('threejs');if(flutter)types.push('flutter');if(blender)types.push('blender');if(pjExists('Cargo.toml'))types.push('rust');if(pkg&&!react)types.push('node');
    for(const d of ['Assets','ProjectSettings','Packages','src','public','android','ios'])if(pjExists(d))important.push(d);
    if(unity)availableIntegrations.push('unity');if(blender||available('blender'))availableIntegrations.push('blender');if(react||three)availableIntegrations.push('browser');
    if(available('ffmpeg'))availableIntegrations.push('ffmpeg');if(available('magick'))availableIntegrations.push('imagemagick');if(available('git'))availableIntegrations.push('git');
    const serverPorts=[];for(const p of [3000,4173,5173,8080])serverPorts.push({port:p,likely:['react','threejs','node'].some(t=>types.includes(t))});
    return {project_root:root,detected_project_types:types.length?types:['unknown'],engine_framework:unity?'Unity':three?'React Three Fiber / Three.js':react?'React':flutter?'Flutter':types.includes('rust')?'Rust':types.includes('node')?'Node':'unknown',important_directories:important,available_integrations:[...new Set(availableIntegrations)],development_server_candidates:serverPorts};
  }
  function pjConfig(){
    const p=resolve('.chatgpt-use/config.json',false);if(!fs.existsSync(p))return {path:'.chatgpt-use/config.json',exists:false,value:{}};
    try{return {path:'.chatgpt-use/config.json',exists:true,value:JSON.parse(read(p,262144))};}catch(e){return {path:'.chatgpt-use/config.json',exists:true,value:{},parse_error:String(e.message||e)};}
  }
  function pjGroups(){
    const d=pjDetect(),c=pjConfig(),raw=c.value.toolGroups||{};const auto={unity:d.detected_project_types.includes('unity'),blender:d.detected_project_types.includes('blender'),browser:d.detected_project_types.some(x=>['react','threejs','node'].includes(x)),android:d.detected_project_types.some(x=>['unity','flutter','react-native'].includes(x))};
    const defaults={core:true,git:true,unity:'auto',blender:'auto',browser:'auto',visual:true,audio:true,assets:true,android:'auto'};const groups={};
    for(const g of PROJECT_GROUPS){const v=Object.hasOwn(raw,g)?raw[g]:defaults[g];groups[g]={mode:v,enabled:v==='auto'?!!auto[g]:v!==false};}
    return {groups,config:c.path,config_exists:c.exists,config_error:c.parse_error||null};
  }
  function pjLicense(s){
    const x=String(s||'').trim().toLowerCase();
    if(!x)return {classification:'unknown license',commercial_safe:false,attribution_required:null};
    if(/\b(cc0|public domain|unlicense|mit|apache[- ]?2(?:\.0)?|bsd(?:-2|-3)?|isc|mpl[- ]?2(?:\.0)?)\b/.test(x))return {classification:'commercial-safe asset',commercial_safe:true,attribution_required:!/\b(cc0|public domain|unlicense)\b/.test(x)};
    if(/\b(cc-by(?:-sa)?(?: 4\.0| 3\.0)?|creative commons attribution)\b/.test(x))return {classification:'attribution required',commercial_safe:true,attribution_required:true};
    if(/\b(nc|non[- ]?commercial|personal use only)\b/.test(x))return {classification:'non-commercial only',commercial_safe:false,attribution_required:true};
    return {classification:'unknown license',commercial_safe:false,attribution_required:null};
  }
  handlers.get_project_context=()=>{const d=pjDetect(),g=pjGroups();return {...d,active_tool_groups:Object.fromEntries(Object.entries(g.groups).filter(([,v])=>v.enabled).map(([k])=>[k,true])),tool_groups:g.groups,config:{path:g.config,exists:g.config_exists,error:g.config_error}};};
  handlers.tool_groups_status=()=>pjGroups();
  handlers.dependency_doctor=()=>{
    const d=pjDetect();const names=['node','npm','npx','git','ffmpeg','ffprobe','magick','blender','uv','uvx','python','python3','adb','chrome-use','winapp','powershell'];
    const dependencies=names.map(name=>{const found=available(name)||(name==='powershell'?available('pwsh'):null);return {name,status:found?'OK':'Missing',path:found,installed:!!found,available:!!found&&!/\.(cmd|bat)$/i.test(found),runtime_verified:false,verification:'not verified; executable discovery only'};});
    return {project:d,dependencies,optional_missing:dependencies.filter(x=>x.status==='Missing').map(x=>x.name),note:'Missing optional dependencies do not fail chatgpt-use. Unity Editor is usually not on PATH and is checked separately by unity_mcp_setup_status.'};
  };
  handlers.capabilities=()=>{
    const d=pjDetect(),g=pjGroups(),dep=handlers.dependency_doctor();
    const has=n=>!!dep.dependencies.find(x=>x.name===n&&x.status==='OK');
    return {current_project:d.engine_framework,tool_groups:g.groups,dependencies:dep.dependencies,runtime_verified:false,available:{file_editing:true,git:has('git'),browser_automation:g.groups.browser.enabled,real_chrome:has('chrome-use'),desktop_computer_use:has('winapp'),desktop_pointer_fallback:has('powershell'),visual_qa:g.groups.visual.enabled,audio_processing:g.groups.audio.enabled&&has('ffmpeg'),procedural_audio:g.groups.audio.enabled,image_optimization:g.groups.assets.enabled&&has('magick'),blender:g.groups.blender.enabled&&has('blender'),android:g.groups.android.enabled&&has('adb')},note:'Desktop semantic automation requires Microsoft winapp CLI; coordinate pointer fallback uses Windows PowerShell. External Unity/Blender MCP runtime connectivity is reported separately and must be verified against a running editor.'};
  };
  handlers.classify_asset_license=a=>{const r=pjLicense(str(a,'license'));return {...r,license:a.license,commercial_project:a.commercial_project!==false,allowed_for_automatic_use:r.commercial_safe===true,rule:r.commercial_safe?'Commercial-safe under declared license; preserve attribution when required.':'Do not automatically add this asset to a potentially commercial project.'};};
  handlers.inspect_asset=a=>{const p=resolve(str(a,'path'));const st=fs.statSync(p);if(!st.isFile())fail('regular file required');const ext=path.extname(p).toLowerCase();const out={path:p,size:st.size,extension:ext};if(['.png','.jpg','.jpeg','.webp'].includes(ext)){const inf=handlers.file_info?handlers.file_info({path:a.path}):null;if(inf)Object.assign(out,inf);}if(['.glb','.gltf','.fbx','.obj','.blend'].includes(ext))out.note='3D geometry/material counts require Blender or a format-specific parser; no destructive optimization is attempted.';return out;};
  handlers.find_duplicate_assets=a=>{const base=resolve(a.path||'.',false),max=Number.isSafeInteger(a.max_files)?Math.max(1,Math.min(5000,a.max_files)):2000,seen=new Map(),dupes=[];let count=0;const stack=[base];while(stack.length&&count<max){const d=stack.pop();for(const e of fs.readdirSync(d,{withFileTypes:true})){if(['.git','node_modules','Library','Temp','build','dist','.chatgpt-use'].includes(e.name))continue;const p=path.join(d,e.name);if(e.isDirectory())stack.push(p);else if(e.isFile()){count++;const st=fs.statSync(p);if(st.size>64*1024*1024)continue;const h=sha(read(p,Math.min(64*1024*1024,st.size+1)));if(seen.has(h))dupes.push({first:path.relative(root,seen.get(h)),duplicate:path.relative(root,p),size:st.size});else seen.set(h,p);if(count>=max)break;}}}return {scanned:count,duplicates:dupes.slice(0,200),truncated:count>=max};};
  handlers.performance_inspect=()=>{const d=pjDetect(),warnings=[];const roots=['Assets','public','src/assets'];for(const rel of roots){let dir;try{dir=resolve(rel,false);}catch{continue;}if(!fs.existsSync(dir))continue;const stack=[dir];let n=0;while(stack.length&&n<3000){const x=stack.pop();for(const e of fs.readdirSync(x,{withFileTypes:true})){const p=path.join(x,e.name);if(e.isDirectory())stack.push(p);else if(e.isFile()){n++;const st=fs.statSync(p),ext=path.extname(p).toLowerCase();if(['.png','.jpg','.jpeg','.webp'].includes(ext)&&st.size>4*1024*1024)warnings.push({kind:'large_image',path:path.relative(root,p),size:st.size});if(['.wav','.mp3','.ogg','.m4a'].includes(ext)&&st.size>8*1024*1024)warnings.push({kind:'large_audio',path:path.relative(root,p),size:st.size});if(['.fbx','.glb','.gltf','.obj'].includes(ext)&&st.size>20*1024*1024)warnings.push({kind:'large_3d_asset',path:path.relative(root,p),size:st.size});if(warnings.length>=200)break;}}}}return {project:d.engine_framework,warnings,note:'Lightweight static heuristics only; this does not replace Unity Profiler or browser performance profiling.'};};
})();