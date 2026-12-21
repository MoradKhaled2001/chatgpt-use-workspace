const lspBackends={rust:{program:'rust-analyzer',args:[],extensions:['.rs'],language:'rust'},cpp:{program:'clangd',args:['--background-index=false'],extensions:['.c','.h','.cpp','.hpp','.cc'],language:'cpp'},python:{program:'pylsp',args:[],extensions:['.py'],language:'python'}};
handlers.code_intelligence_status=()=>({backends:Object.entries(lspBackends).map(([name,b])=>({name,program:b.program,executable:available(b.program),extensions:b.extensions})),positions:'zero-based line and UTF-16 character',scope:'on-disk source; fresh LSP session per call; no fake grep-based semantic results'});
async function lsp(a,method){
  trusted();const file=a.path?resolve(a.path,false):null;
  const backend=a.backend?lspBackends[a.backend]:Object.values(lspBackends).find(b=>b.extensions.includes(path.extname(file||'')));
  if(!backend)fail('select backend rust/cpp/python or supply a recognized source path');
  const exe=available(backend.program);if(!exe||/\.(cmd|bat)$/i.test(exe))fail(`${backend.program} native executable unavailable; install language server on PATH`);
  const child=cp.spawn(exe,backend.args,{cwd:root,windowsHide:true,stdio:['pipe','pipe','ignore']});children.add(child);
  const pending=new Map();let buffer=Buffer.alloc(0),seq=1,fatal=null;const notifications=[];
  function frame(message){const b=Buffer.from(JSON.stringify({jsonrpc:'2.0',...message}));child.stdin.write(`Content-Length: ${b.length}\r\n\r\n`);child.stdin.write(b);}
  function rejectAll(error){fatal=error;for(const {reject,timer} of pending.values()){clearTimeout(timer);reject(error);}pending.clear();}
  child.on('error',rejectAll);child.on('exit',()=>rejectAll(new Error('language server exited')));child.stdin.on('error',rejectAll);
  child.stdout.on('data',b=>{
    try{
      buffer=Buffer.concat([buffer,b]);if(buffer.length>2*1024*1024)fail('LSP message buffer exceeds 2 MiB');
      while(true){const end=buffer.indexOf('\r\n\r\n');if(end<0)break;const h=buffer.subarray(0,end).toString(),m=h.match(/Content-Length:\s*(\d+)/i);if(!m)fail('invalid LSP framing');const length=+m[1];if(length>2*1024*1024)fail('LSP frame exceeds limit');if(buffer.length<end+4+length)break;const v=JSON.parse(buffer.subarray(end+4,end+4+length));buffer=buffer.subarray(end+4+length);
        if(v.method&&v.id!==undefined){const result=v.method==='workspace/configuration'?(v.params?.items||[]).map(()=>null):v.method==='workspace/applyEdit'?{applied:false,failureReason:'lookup-only client'}:null;frame({id:v.id,result});}
        else if(v.id!==undefined){const p=pending.get(v.id);if(p){pending.delete(v.id);clearTimeout(p.timer);v.error?p.reject(new Error(v.error.message)):p.resolve(v.result);}}
        else if(v.method==='textDocument/publishDiagnostics'){notifications.push(v.params);if(notifications.length>100)notifications.shift();}
      }
    }catch(e){rejectAll(e);child.kill();}
  });
  function rpc(method,params){if(fatal)return Promise.reject(fatal);return new Promise((resolve,reject)=>{const key=seq++,timer=setTimeout(()=>{pending.delete(key);reject(new Error(`LSP ${method} timeout; index may not be ready`));},6000);pending.set(key,{resolve,reject,timer});frame({id:key,method,params});});}
  const uri=require('node:url').pathToFileURL;
  try{
    const init=await rpc('initialize',{processId:process.pid,rootUri:uri(root+path.sep).href,capabilities:{textDocument:{publishDiagnostics:{},diagnostic:{}},workspace:{configuration:true}},workspaceFolders:[{uri:uri(root+path.sep).href,name:path.basename(root)}]});
    frame({method:'initialized',params:{}});
    if(file)frame({method:'textDocument/didOpen',params:{textDocument:{uri:uri(file).href,languageId:backend.language,version:1,text:read(file,1024*1024).toString('utf8')}}});
    let result;
    if(method==='diagnostics'){
      if(init.capabilities?.diagnosticProvider)result=await rpc('textDocument/diagnostic',{textDocument:{uri:uri(file).href}});
      else{await new Promise(r=>setTimeout(r,1200));result={notifications,complete:false,note:'Bounded publishDiagnostics observation; absence does not establish a clean build. Use project_diagnostics for compiler checks.'};}
    }else{
      const params=method==='workspace/symbol'?{query:typeof a.query==='string'?a.query:''}:{textDocument:{uri:uri(file).href}};
      if(['textDocument/definition','textDocument/references','textDocument/hover','textDocument/implementation'].includes(method))params.position={line:num(a,'line',0,0,1000000),character:num(a,'character',0,0,1000000)};
      if(method==='textDocument/references')params.context={includeDeclaration:true};
      result=await rpc(method,params);
    }
    const serialized=JSON.stringify(result);if(Buffer.byteLength(serialized)>TEXT)fail('semantic response exceeds 64 KiB; narrow the query');
    return {backend:backend.program,result,capabilities:init.capabilities,scope:'LSP may reference dependencies outside workspace; file tools still enforce allowed roots'};
  }finally{rejectAll(new Error('session closed'));child.stdin.destroy();child.kill();children.delete(child);}
}
for(const [name,method] of Object.entries({go_to_definition:'textDocument/definition',find_references:'textDocument/references',hover_info:'textDocument/hover',document_symbols:'textDocument/documentSymbol',workspace_symbols:'workspace/symbol',find_implementations:'textDocument/implementation',diagnostics:'diagnostics'}))handlers[name]=a=>lsp(a,method);
