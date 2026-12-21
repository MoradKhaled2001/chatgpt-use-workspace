function device(a){const d=a.device;if(d!==undefined&&(typeof d!=='string'||!/^[A-Za-z0-9_.:\[\]-]{1,160}$/.test(d)))fail('invalid device serial');return d?['-s',d]:[];}
function pkg(a){const s=str(a,'package');if(!/^[A-Za-z][A-Za-z0-9_]*(?:\.[A-Za-z][A-Za-z0-9_]*)+$/.test(s))fail('invalid Android package name');return s;}
function remote(a){const s=str(a,'remote');if(!/^\/(?:sdcard|storage\/emulated\/0|data\/local\/tmp)\/[A-Za-z0-9_./-]+$/.test(s)||s.split('/').includes('..'))fail('device paths restricted to shared storage or /data/local/tmp');return s;}
async function adb(a,args){trusted();return checked('adb',[...device(a),...args]);}
handlers.adb_devices=async()=>{trusted();const text=(await checked('adb',['devices','-l'])).toString('utf8');return {devices:text.split(/\r?\n/).slice(1).filter(l=>l.trim()).slice(0,100).map(l=>{const [serial,status,...details]=l.trim().split(/\s+/);return {serial,status,details:details.join(' ')};})};};
handlers.install_apk=async a=>{const p=resolve(str(a,'path'));if(path.extname(p).toLowerCase()!=='.apk'||!fs.statSync(p).isFile())fail('regular .apk required');return {output:(await adb(a,['install','-r',p])).toString()};};
handlers.uninstall_app=async a=>{if(a.confirm!==true)fail('confirm:true required to uninstall app and delete its data');return {output:(await adb(a,['uninstall',pkg(a)])).toString()};};
handlers.launch_app=async a=>({output:(await adb(a,['shell','monkey','-p',pkg(a),'-c','android.intent.category.LAUNCHER','1'])).toString()});
handlers.stop_app=async a=>({output:(await adb(a,['shell','am','force-stop',pkg(a)])).toString()});
handlers.clear_app_data=async a=>{if(a.confirm!==true)fail('confirm:true required to clear app data');return {output:(await adb(a,['shell','pm','clear',pkg(a)])).toString()};};
handlers.get_package_info=async a=>({output:(await adb(a,['shell','dumpsys','package',pkg(a)])).toString().slice(0,TEXT)});
handlers.list_installed_packages=async a=>({packages:(await adb(a,['shell','pm','list','packages'])).toString().split(/\r?\n/).filter(Boolean).slice(0,1000)});
handlers.logcat=async a=>({text:(await adb(a,['logcat','-d','-t',String(num(a,'lines',200,1,2000))])).toString().slice(-TEXT)});
handlers.start_logcat_session=a=>{trusted();return {argv:['adb',...device(a),'logcat','-v','threadtime'],cwd:'.',label:'logcat'};};
handlers.screenshot_device=handlers.screenshot_ui=async a=>{const b=await adb(a,['exec-out','screencap','-p']);if(!b.subarray(0,8).equals(Buffer.from([137,80,78,71,13,10,26,10])))fail('ADB did not return PNG');const p=put(str(a,'path'),b);record(p,'screenshot');return info(p);};
handlers.pull_file_from_device=async a=>{const p=resolve(str(a,'path'));if(fs.existsSync(p))fail('destination exists');const b=await adb(a,['exec-out','cat',remote(a)]);put(p,b);record(p,'device-pull');return info(p);};
handlers.push_file_to_device=async a=>{const p=resolve(str(a,'path'));if(!fs.statSync(p).isFile()||fs.statSync(p).size>LIMIT)fail('regular file up to 256 MiB required');return {output:(await adb(a,['push',p,remote(a)])).toString()};};
handlers.tap=async a=>({output:(await adb(a,['shell','input','tap',String(num(a,'x',undefined,0,20000)),String(num(a,'y',undefined,0,20000))])).toString()});
handlers.swipe=async a=>({output:(await adb(a,['shell','input','swipe',...['x1','y1','x2','y2'].map(k=>String(num(a,k,undefined,0,20000))),String(num(a,'duration_ms',300,1,10000))])).toString()});
handlers.type_text=async a=>{const s=str(a,'text');if(s.length>1000||!/^[A-Za-z0-9 ._@+-]+$/.test(s))fail('ADB input supports conservative ASCII only; punctuation/Unicode require an IME backend');return {output:(await adb(a,['shell','input','text',s.replace(/ /g,'%s')])).toString()};};
handlers.press_key=async a=>({output:(await adb(a,['shell','input','keyevent',String(num(a,'keycode',undefined,0,288))])).toString()});
handlers.press_back=a=>handlers.press_key({...a,keycode:4});handlers.press_home=a=>handlers.press_key({...a,keycode:3});
function xmlDecode(s){return s.replace(/&quot;/g,'"').replace(/&apos;/g,"'").replace(/&lt;/g,'<').replace(/&gt;/g,'>').replace(/&amp;/g,'&');}
async function elements(a){const xml=(await adb(a,['exec-out','uiautomator','dump','/dev/tty'])).toString();if(!xml.includes('<hierarchy'))fail('UIAutomator did not produce a hierarchy; device may be locked or backend unavailable');const out=[];for(const m of xml.matchAll(/<node\s+([^>]+)>/g)){const v={};for(const p of m[1].matchAll(/([a-zA-Z-]+)="([^"]*)"/g))v[p[1]]=xmlDecode(p[2]);out.push(v);if(out.length===1000)break;}return out;}
handlers.list_ui_elements=async a=>({elements:await elements(a),limit:1000});
handlers.find_element=async a=>{const allowed=['text','resource-id','content-desc'];if(!allowed.includes(a.by))fail('by must be text, resource-id or content-desc');const value=str(a,'value');return {elements:(await elements(a)).filter(e=>e[a.by]===value).slice(0,100)};};
handlers.wait_for_element=async a=>{const end=Date.now()+num(a,'timeout_ms',5000,1,15000);do{const r=await handlers.find_element(a);if(r.elements.length)return {...r,found:true};await new Promise(r=>setTimeout(r,250));}while(Date.now()<end);return {found:false,elements:[],timed_out:true};};
