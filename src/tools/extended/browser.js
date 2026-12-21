// Optional Playwright; only this isolated test browser is controlled.
let browser=null;const pages=new Map();
function optional(name){try{return require(name);}catch{fail(`optional backend ${name} unavailable; install it in the server runtime search path (NODE_PATH). No automatic installation is performed.`);}}
function page(a){const p=pages.get(str(a,'page_id'));if(!p)fail('unknown or closed page');return p;}
handlers.open_page=async a=>{
  trusted();const url=localUrl(str(a,'url')).href;if(pages.size>=8)fail('8 pages open; close one first');
  if(!browser)browser=await optional('playwright').chromium.launch({headless:true,timeout:15000});
  const context=await browser.newContext({serviceWorkers:'block',acceptDownloads:false});
  // Fulfill through a bounded Node request: never let Chromium follow an HTTP
  // redirect around the route allowlist. All HTTP redirects are refused.
  await context.route('**/*',async route=>{try{
    const q=route.request(),u=localUrl(q.url()),body=q.postDataBuffer();
    if(body&&body.length>2*1024*1024)fail('browser request body exceeds 2 MiB');
    const response=await fetch(u,{method:q.method(),headers:q.headers(),body:body||undefined,redirect:'error',signal:AbortSignal.timeout(15000)});
    let size=0;const chunks=[];if(response.body)for await(const chunk of response.body){size+=chunk.length;if(size>16*1024*1024)fail('browser response exceeds 16 MiB');chunks.push(Buffer.from(chunk));}
    const headers=Object.fromEntries(response.headers);delete headers['content-encoding'];delete headers['content-length'];delete headers['transfer-encoding'];
    await route.fulfill({status:response.status,headers,body:Buffer.concat(chunks)});
  }catch{await route.abort();}});
  // WebSockets need their own routing policy; require a recent Playwright.
  if(typeof context.routeWebSocket!=='function'){await context.close();fail('Playwright >=1.48 required for WebSocket network isolation');}
  await context.routeWebSocket('**/*',ws=>{try{localUrl(ws.url().replace(/^ws:/,'http:').replace(/^wss:/,'https:'));ws.connectToServer();}catch{ws.close();}});
  const p=await context.newPage(),entry={p,context,console:[],network:[],created:Date.now()};
  p.setDefaultTimeout(10000);p.on('dialog',d=>d.dismiss());
  p.on('console',m=>{entry.console.push({type:m.type(),text:m.text().slice(0,2000)});if(entry.console.length>200)entry.console.shift();});
  p.on('pageerror',e=>{entry.console.push({type:'pageerror',text:e.message.slice(0,2000)});if(entry.console.length>200)entry.console.shift();});
  p.on('response',r=>{const u=new URL(r.url());entry.network.push({method:r.request().method(),url:u.origin+u.pathname,status:r.status()});if(entry.network.length>200)entry.network.shift();});
  try{await p.goto(url,{waitUntil:'domcontentloaded',timeout:15000});}catch(e){await context.close();throw e;}
  const page_id=id();pages.set(page_id,entry);return {page_id,url:p.url(),title:await p.title()};
};
handlers.navigate=async a=>{trusted();const e=page(a);await e.p.goto(localUrl(str(a,'url')).href,{waitUntil:'domcontentloaded',timeout:15000});return {url:e.p.url(),title:await e.p.title()};};
handlers.click_element=async a=>{trusted();await page(a).p.locator(str(a,'selector')).click();return {clicked:true};};
handlers.type_into=async a=>{trusted();const text=typeof a.text==='string'?a.text:fail('text required');if(text.length>TEXT)fail('text exceeds 64 KiB');await page(a).p.locator(str(a,'selector')).fill(text);return {filled:true};};
handlers.wait_for_selector=async a=>{trusted();await page(a).p.locator(str(a,'selector')).waitFor({state:'visible',timeout:num(a,'timeout_ms',5000,1,15000)});return {visible:true};};
handlers.take_page_screenshot=async a=>{trusted();const p=resolve(str(a,'path'));const b=await page(a).p.screenshot({type:'png',fullPage:a.full_page===true,timeout:15000});if(b.length>16*1024*1024)fail('screenshot exceeds 16 MiB');put(p,b);record(p,'browser-screenshot');return info(p);};
handlers.read_console_logs=a=>({events:page(a).console.splice(0,200)});
handlers.read_network_requests=a=>({events:page(a).network.splice(0,200),note:'URLs omit query strings; request headers and bodies are not captured'});
handlers.list_pages=()=>({pages:[...pages].map(([page_id,e])=>({page_id,url:e.p.url()}))});
handlers.close_page=async a=>{const key=str(a,'page_id'),e=page(a);await e.context.close();pages.delete(key);if(!pages.size&&browser){await browser.close();browser=null;}return {closed:true};};
