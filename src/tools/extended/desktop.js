'use strict';
(function(){
function windowsOnly(){if(process.platform!=='win32')fail('desktop computer tools currently require Windows');}
function desktopTrusted(){trusted();windowsOnly();}
function successful(v){if(v===false||v?.success===false||v?.ok===false||v?.verified===false||v?.found===false||v?.timed_out===true||v?.error)fail('desktop backend did not verify completion: '+JSON.stringify(v).slice(0,512));return v;}
function hwnd(v){const s=String(v);if(!/^(?:0x[0-9a-fA-F]{1,16}|[0-9]{1,20})$/.test(s)||BigInt(s)<=0n||BigInt(s)>0x7fffffffffffffffn)fail('invalid hwnd');return BigInt(s).toString();}
function matchesWindow(a,s){
  if(!s||!s.hwnd||!s.process||!s.bounds||!Array.isArray(s.monitors)||!s.monitors.length)fail('foreground window could not be verified');
  if(a.hwnd!==undefined&&hwnd(a.hwnd)!==hwnd(s.hwnd)||a.expected_hwnd!==undefined&&hwnd(a.expected_hwnd)!==hwnd(s.hwnd))fail('foreground window changed; input action aborted');
  const expected=a.expected_process||a.app;
  if(expected&&expected.replace(/\.exe$/i,'').toLowerCase()!==s.process.replace(/\.exe$/i,'').toLowerCase())fail('foreground process changed; input action aborted');
  if(a.expected_title!==undefined&&a.expected_title!==s.title)fail('foreground title changed; input action aborted');
  return s;
}
function coordinate(s,x,y){
  if(!Number.isSafeInteger(x)||!Number.isSafeInteger(y)||!s.monitors.some(b=>x>=b.left&&x<b.right&&y>=b.top&&y<b.bottom)||x<s.bounds.left||x>=s.bounds.right||y<s.bounds.top||y>=s.bounds.bottom)fail('coordinates outside target window or physical monitor');
}
const riskPattern=/\b(delete|remove|uninstall|clear\s*data|send|submit|publish|purchase|pay|checkout|confirm\s*order|transfer|upload|share|post|account|security|permission|install|close|shutdown|restart|erase)\b|حذف|إزالة|ارسال|إرسال|شراء|دفع|نشر|مشاركة|تثبيت|إغلاق|صلاحيات|删除|发送|购买|supprimer|envoyer|eliminar|enviar/i;
function actionGuard(name,a,semantic){
  const opaque=name==='computer_pointer'||(name==='computer_send_keys'&&a.verbatim!==true)||name==='computer_pen'||name==='computer_touch';
  const risky=opaque||(name==='computer_send_keys'&&/[\x00-\x1f\x7f]/.test(String(a.keys||'')))||a.allow_system_keys===true||a.high_risk===true||a.eraser===true||riskPattern.test(JSON.stringify([a.selector,a.from,a.to,a.action,semantic]));
  if(risky&&a.confirm!==true)fail('high-risk or opaque desktop action requires explicit per-action confirm:true; general task approval is insufficient');
  if(name==='computer_send_keys'&&a.verbatim!==true){
    const keys=String(a.keys||'');
    if(a.allow_system_keys!==true&&(/\b(win|windows|lwin|rwin|alt|delete|del|backspace|f4|escape|esc)\b|[\^%+#{}]/i.test(keys)))fail('system/global keyboard shortcuts require allow_system_keys:true and confirm:true');
  }
}
async function nativeState(a={},pointer=false){
  desktopTrusted();const ps=available('powershell')||available('pwsh');if(!ps)fail('PowerShell unavailable for foreground verification');
  const script=path.join(state,id()+'.ps1');
  fs.writeFileSync(script,`param([string]$Payload)
$ErrorActionPreference='Stop'
$q=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($Payload))|ConvertFrom-Json
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class DesktopGuard {
 [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left,Top,Right,Bottom; }
 [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X,Y; public POINT(int x,int y){X=x;Y=y;} }
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h,StringBuilder s,int n);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out RECT r);
 [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
 [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h,uint f);
 [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
 [DllImport("user32.dll")] public static extern void mouse_event(uint f,uint x,uint y,uint d,UIntPtr e);
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
'@
[DesktopGuard]::SetProcessDPIAware()|Out-Null
$h=[DesktopGuard]::GetForegroundWindow()
if($h -eq [IntPtr]::Zero){throw 'No foreground window'}
[uint32]$processIdValue=0
[DesktopGuard]::GetWindowThreadProcessId($h,[ref]$processIdValue)|Out-Null
$p=Get-Process -Id $processIdValue
$title=New-Object Text.StringBuilder 4096
[DesktopGuard]::GetWindowText($h,$title,4096)|Out-Null
$r=New-Object DesktopGuard+RECT
if(-not [DesktopGuard]::GetWindowRect($h,[ref]$r)){throw 'Window bounds unavailable'}
$monitors=@([Windows.Forms.Screen]::AllScreens|ForEach-Object {@{left=$_.Bounds.Left;top=$_.Bounds.Top;right=$_.Bounds.Right;bottom=$_.Bounds.Bottom}})
$snapshot=@{hwnd=$h.ToInt64().ToString();pid=$processIdValue;process=$p.ProcessName;title=$title.ToString();bounds=@{left=$r.Left;top=$r.Top;right=$r.Right;bottom=$r.Bottom};monitors=$monitors}
if($q.pointer){
 if($snapshot.hwnd -ne $q.expected_hwnd -or $snapshot.pid -ne $q.expected_pid -or $snapshot.title -cne $q.expected_title){throw 'foreground window changed; pointer action aborted'}
 if(($snapshot.bounds|ConvertTo-Json -Compress) -ne ($q.bounds|ConvertTo-Json -Compress)){
  if($r.Left -ne $q.bounds.left -or $r.Top -ne $q.bounds.top -or $r.Right -ne $q.bounds.right -or $r.Bottom -ne $q.bounds.bottom){throw 'window bounds changed; pointer action aborted'}
 }
 function Check-Point([int]$x,[int]$y){
  if([DesktopGuard]::GetForegroundWindow() -ne $h){throw 'foreground window changed; pointer action aborted'}
  $inside=$false;foreach($m in $monitors){if($x -ge $m.left -and $x -lt $m.right -and $y -ge $m.top -and $y -lt $m.bottom){$inside=$true}}
  if(-not $inside -or $x -lt $r.Left -or $x -ge $r.Right -or $y -lt $r.Top -or $y -ge $r.Bottom){throw 'coordinates outside target window or physical monitor'}
  $hit=[DesktopGuard]::GetAncestor([DesktopGuard]::WindowFromPoint([DesktopGuard+POINT]::new($x,$y)),2)
  if($hit -ne $h){throw 'pointer target is obscured by another window'}
 }
 Check-Point $q.x $q.y
 if($q.action -eq 'drag'){for($i=1;$i -le 12;$i++){Check-Point ([int]($q.x+($q.x2-$q.x)*$i/12)) ([int]($q.y+($q.y2-$q.y)*$i/12))}}
 if(-not [DesktopGuard]::SetCursorPos($q.x,$q.y)){throw 'SetCursorPos failed'}
 Check-Point $q.x $q.y
 switch($q.action){
  'move' {}
  'click' {try{[DesktopGuard]::mouse_event(2,0,0,0,[UIntPtr]::Zero)}finally{[DesktopGuard]::mouse_event(4,0,0,0,[UIntPtr]::Zero)}}
  'double-click' {1..2|ForEach-Object {Check-Point $q.x $q.y;try{[DesktopGuard]::mouse_event(2,0,0,0,[UIntPtr]::Zero)}finally{[DesktopGuard]::mouse_event(4,0,0,0,[UIntPtr]::Zero)}}}
  'right-click' {try{[DesktopGuard]::mouse_event(8,0,0,0,[UIntPtr]::Zero)}finally{[DesktopGuard]::mouse_event(16,0,0,0,[UIntPtr]::Zero)}}
  'drag' {try{[DesktopGuard]::mouse_event(2,0,0,0,[UIntPtr]::Zero);for($i=1;$i -le 12;$i++){$nx=[int]($q.x+($q.x2-$q.x)*$i/12);$ny=[int]($q.y+($q.y2-$q.y)*$i/12);Check-Point $nx $ny;if(-not [DesktopGuard]::SetCursorPos($nx,$ny)){throw 'SetCursorPos failed'};Start-Sleep -Milliseconds 12}}finally{[DesktopGuard]::mouse_event(4,0,0,0,[UIntPtr]::Zero)}}
  'scroll' {$delta=[BitConverter]::ToUInt32([BitConverter]::GetBytes([int]($q.amount*120)),0);[DesktopGuard]::mouse_event(2048,0,0,$delta,[UIntPtr]::Zero)}
  default {throw 'invalid pointer action'}
 }
}
$snapshot|ConvertTo-Json -Depth 6 -Compress
`,{flag:'wx',mode:0o600});
  try{return JSON.parse((await checked(ps,['-NoProfile','-NonInteractive','-File',script,Buffer.from(JSON.stringify({...a,pointer})).toString('base64')])).toString('utf8').trim());}finally{fs.unlinkSync(script);}
}
function target(a,optional=false){
  const hasApp=typeof a.app==='string'&&a.app.length>0;
  const hasHwnd=(typeof a.hwnd==='string'&&a.hwnd.length>0)||Number.isSafeInteger(a.hwnd);
  if(hasApp&&hasHwnd)fail('pass app or hwnd, not both');
  if(!hasApp&&!hasHwnd){if(optional)return [];fail('app or hwnd is required');}
  if(hasApp){if(a.app.length>512||/[\r\n\0]/.test(a.app))fail('invalid app target');return ['-a',a.app];}
  return ['-w',hwnd(a.hwnd)];
}
function selector(a,key='selector'){const s=str(a,key);if(s.length>1024||/[\r\n\0]/.test(s))fail(key+': invalid selector');return s;}
function point(v,key){if(typeof v!=='string'||!/^[-]?\d{1,6},[-]?\d{1,6}$/.test(v))fail(key+': use screen coordinates x,y or an element selector');const [x,y]=v.split(',').map(Number);if(Math.abs(x)>100000||Math.abs(y)>100000)fail(key+': coordinates out of range');return [x,y];}
function endpoint(v,key){if(typeof v!=='string'||!v||v.length>1024||/[\r\n\0]/.test(v))fail(key+': invalid endpoint');if(v.includes(','))point(v,key);return v;}
async function winappJson(args){
  desktopTrusted();
  if(!available('winapp'))fail('winapp unavailable; install the free Microsoft CLI with: winget install Microsoft.winappcli --source winget');
  const out=await checked('winapp',[...args,'--json'],{env:{...process.env,WINAPP_CLI_TELEMETRY_OPTOUT:'1'}});const text=out.toString('utf8').trim();if(!text)return {};
  let value;try{value=JSON.parse(text);}catch{fail('winapp returned non-JSON output; update winapp CLI or inspect it manually');}return successful(value);
}
handlers.computer_status=async()=>{
  desktopTrusted();const winapp=available('winapp'),chrome=available('chrome-use'),adb=available('adb'),powershell=available('powershell')||available('pwsh');
  let probe={runtime_verified:false,reason:'winapp unavailable'};
  if(winapp)try{const windows=await winappJson(['ui','list-windows']);if(!Array.isArray(windows)&&!Array.isArray(windows.windows))fail('unrecognized windows response');probe={runtime_verified:true,window_count:(Array.isArray(windows)?windows:windows.windows).length};}catch(e){probe.reason=String(e.message||e);}
  return {platform:process.platform,backends:{winapp,chrome_use:chrome,adb,powershell},probe,ready:{desktop_semantic:probe.runtime_verified,desktop_pointer:false,browser:false,android:false},discovery:{desktop_pointer:!!powershell,browser:!!chrome,android:!!adb},note:'Only the read-only WinApp window probe is runtime verified. Input, browser and Android integrations require separate verification. Web: chrome-use; Windows: computer_*; Android: ADB/UIAutomator.'};
};
handlers.computer_list_windows=async a=>winappJson(['ui','list-windows',...target(a,true),...(a.show_hidden===true?['--show-hidden']:[])]);
handlers.computer_inspect=async a=>{const args=['ui','inspect'];if(a.selector!==undefined)args.push(selector(a));args.push(...target(a));if(a.interactive===true)args.push('--interactive');if(a.hide_offscreen===true)args.push('--hide-offscreen');if(Number.isSafeInteger(a.depth))args.push('--depth',String(Math.max(1,Math.min(20,a.depth))));return winappJson(args);};
handlers.computer_search=async a=>{const args=['ui','search',selector(a,'query'),...target(a)];if(Number.isSafeInteger(a.max))args.push('--max',String(Math.max(1,Math.min(200,a.max))));return winappJson(args);};
handlers.computer_get_value=async a=>winappJson(['ui','get-value',selector(a),...target(a)]);
handlers.computer_get_property=async a=>{const args=['ui','get-property',selector(a),...target(a)];if(a.property!==undefined)args.push('--property',selector(a,'property'));return winappJson(args);};
handlers.computer_set_value=async a=>{desktopTrusted();const value=typeof a.value==='string'?a.value:fail('value: string required');if(value.length>65536)fail('value too long');return winappJson(['ui','set-value',selector(a),value,...target(a)]);};
handlers.computer_invoke=async a=>{const args=['ui','invoke',selector(a),...target(a)];if(a.action!==undefined)args.push('--action',a.action);return winappJson(args);};
handlers.computer_click=async a=>{const args=['ui','click',selector(a),...target(a)];if(a.button==='right')args.push('--right');else if(a.double===true)args.push('--double');return winappJson(args);};
handlers.computer_hover=async a=>{const args=['ui','hover',selector(a),...target(a)];if(Number.isSafeInteger(a.dwell_ms))args.push('--dwell-time',String(Math.max(0,Math.min(10000,a.dwell_ms))));return winappJson(args);};
handlers.computer_drag=async a=>{const args=['ui','drag',endpoint(a.from,'from'),endpoint(a.to,'to'),...target(a)];if(a.button==='right')args.push('--right');if(Number.isSafeInteger(a.hold_ms))args.push('--hold-ms',String(Math.max(0,Math.min(10000,a.hold_ms))));if(Number.isSafeInteger(a.dwell_ms))args.push('--dwell-ms',String(Math.max(0,Math.min(10000,a.dwell_ms))));return winappJson(args);};
handlers.computer_scroll=async a=>{const args=['ui','scroll',selector(a),...target(a)];const modes=[a.direction!==undefined,a.to!==undefined,a.wheel!==undefined].filter(Boolean).length;if(modes!==1)fail('pass exactly one of direction, to, or wheel');if(a.direction!==undefined)args.push('--direction',a.direction);if(a.to!==undefined)args.push('--to',a.to);if(a.wheel!==undefined){if(!Number.isSafeInteger(a.wheel)||a.wheel===0||Math.abs(a.wheel)>100)fail('wheel must be -100..-1 or 1..100');args.push('--wheel',String(a.wheel));}return winappJson(args);};
handlers.computer_send_keys=async a=>{desktopTrusted();const keys=str(a,'keys');if(keys.length>16384)fail('keys payload too long');const args=['ui','send-keys',keys,...target(a)];if(a.selector!==undefined)args.push('--target',selector(a));if(a.verbatim===true)args.push('--verbatim');if(a.send_input===true)args.push('--via','send-input');if(a.allow_system_keys===true)args.push('--allow-system-keys');return winappJson(args);};
handlers.computer_focus=async a=>winappJson(['ui','focus',selector(a),...target(a)]);
handlers.computer_get_focused=async a=>winappJson(['ui','get-focused',...target(a)]);
handlers.computer_scroll_into_view=async a=>winappJson(['ui','scroll-into-view',selector(a),...target(a)]);
handlers.computer_wait_for=async a=>{const args=['ui','wait-for',selector(a),...target(a)];if(Number.isSafeInteger(a.timeout_ms))args.push('--timeout',String(Math.max(1,Math.min(30000,a.timeout_ms))));if(a.gone===true)args.push('--gone');if(a.value!==undefined){if(typeof a.value!=='string'||a.value.length>4096)fail('invalid value');args.push('--value',a.value);}if(a.contains===true)args.push('--contains');return winappJson(args);};
async function capture(a,recording=false){
  desktopTrusted();target(a);const dest=resolve(str(a,'path'));
  if(fs.existsSync(dest))fail('destination exists; choose a new capture path');
  if(a.focus===true||a.capture_screen===true)fail('capture must be target-scoped without focus mutation; focus explicitly first');
  const ext=recording?'.mp4':'.png';if(path.extname(dest).toLowerCase()!==ext)fail('capture path must end in '+ext);
  fs.mkdirSync(path.dirname(dest),{recursive:true});resolve(dest);
  const staging=fs.mkdtempSync(path.join(path.dirname(dest),'.desktop-capture-'));fs.chmodSync(staging,0o700);
  const tmp=path.join(staging,'capture'+ext);
  try{
    const args=['ui',recording?'record':'screenshot'];if(a.selector!==undefined)args.push(selector(a));
    args.push(...target(a),'--output',tmp);
    if(recording)args.push('--duration-sec',String(num(a,'duration_sec',5,1,15)));
    const result=await winappJson(args);
    if(!fs.existsSync(tmp)||fs.lstatSync(tmp).isSymbolicLink())fail('backend did not produce a regular capture');
    put(dest,read(tmp,LIMIT));const provenance=record(dest,recording?'desktop-recording':'desktop-screenshot');
    return {...result,file:await info(dest),provenance,target:target(a),local_only:true};
  }finally{if(fs.existsSync(tmp))fs.unlinkSync(tmp);fs.rmdirSync(staging);}
}
handlers.computer_screenshot=async a=>capture(a);
handlers.computer_observe=async a=>{
  desktopTrusted();
  const inspectArgs=['ui','inspect',...target(a)];
  if(a.interactive!==false)inspectArgs.push('--interactive');
  if(Number.isSafeInteger(a.depth))inspectArgs.push('--depth',String(Math.max(1,Math.min(20,a.depth))));
  const semantic=await winappJson(inspectArgs);
  const screenshot=await handlers.computer_screenshot({...a,path:str(a,'path'),focus:a.focus===true});
  return {semantic,screenshot,note:'Use semantic selectors first. Use screenshot/pointer coordinates only for canvas or inaccessible UI.'};
};
handlers.computer_verify=async a=>{
  desktopTrusted();
  const waitArgs=['ui','wait-for',selector(a),...target(a)];
  if(Number.isSafeInteger(a.timeout_ms))waitArgs.push('--timeout',String(Math.max(1,Math.min(30000,a.timeout_ms))));
  if(a.gone===true)waitArgs.push('--gone');
  if(a.value!==undefined){if(typeof a.value!=='string'||a.value.length>4096)fail('invalid value');waitArgs.push('--value',a.value);}
  if(a.contains===true)waitArgs.push('--contains');
  const assertion=await winappJson(waitArgs);
  const screenshot=a.path?await handlers.computer_screenshot({...a,path:a.path}):null;
  return {verified:true,assertion,screenshot};
};
handlers.computer_touch=async a=>{const args=['ui','touch'];if(a.selector!==undefined)args.push(selector(a));args.push(...target(a));if(a.at!==undefined){point(a.at,'at');args.push('--at',a.at);}if(a.gesture!==undefined)args.push('--gesture',a.gesture);if(a.to_point!==undefined){point(a.to_point,'to_point');args.push('--to-point',a.to_point);}if(Number.isSafeInteger(a.hold_ms))args.push('--hold-ms',String(Math.max(0,Math.min(10000,a.hold_ms))));if(Number.isSafeInteger(a.distance))args.push('--distance',String(Math.max(1,Math.min(4000,a.distance))));return winappJson(args);};
handlers.computer_pen=async a=>{const args=['ui','pen'];if(a.selector!==undefined)args.push(selector(a));args.push(...target(a));if(a.at!==undefined){point(a.at,'at');args.push('--at',a.at);}if(a.path!==undefined){if(typeof a.path!=='string'||a.path.length>8192||!/^-?\d+,-?\d+(?:\s+-?\d+,-?\d+)*$/.test(a.path))fail('path must be space-separated x,y points');args.push('--path',a.path);}if(typeof a.pressure==='number'){if(a.pressure<0||a.pressure>1)fail('pressure must be 0..1');args.push('--pressure',String(a.pressure));}if(Number.isSafeInteger(a.tilt_x))args.push('--tilt-x',String(Math.max(-90,Math.min(90,a.tilt_x))));if(Number.isSafeInteger(a.tilt_y))args.push('--tilt-y',String(Math.max(-90,Math.min(90,a.tilt_y))));if(a.eraser===true)args.push('--eraser');return winappJson(args);};
handlers.computer_record=async a=>capture(a,true);
handlers.figma_computer_status=async ()=>{
  desktopTrusted();
  if(!available('winapp'))return {ready:false,reason:'winapp missing'};
  try{
    const windows=await winappJson(['ui','list-windows','-a','Figma']);
    const items=Array.isArray(windows)?windows:windows.windows;if(!Array.isArray(items)||!items.length)return {ready:false,target:'Figma',reason:'Figma Desktop not found or window response unrecognized',windows};
    return {ready:true,runtime_verified:true,target:'Figma',windows,workflow:'Use figma_observe first; prefer semantic UIA actions for chrome/toolbars and computer_pointer/computer_drag for canvas objects that UIA cannot expose.'};
  }catch(e){return {ready:false,target:'Figma',reason:String(e.message||e),workflow:'Launch Figma Desktop, then retry. Browser Figma can instead be driven through chrome-use.'};}
};
handlers.figma_observe=async a=>{
  desktopTrusted();
  const status=await handlers.figma_computer_status();if(!status.ready)fail(status.reason);
  const windows=Array.isArray(status.windows)?status.windows:status.windows.windows;
  if(windows.length!==1)fail('multiple Figma windows; use computer_observe with an explicit hwnd');
  const pathArg=str(a,'path');
  return handlers.computer_observe({hwnd:hwnd(windows[0].hwnd),path:pathArg,interactive:true,depth:Number.isSafeInteger(a.depth)?a.depth:8,focus:a.focus===true});
};
handlers.computer_pointer=async a=>{
  desktopTrusted();
  if(a.expected_hwnd===undefined)fail('expected_hwnd is required for coordinate fallback');
  const action=a.action||'move';if(!['move','click','double-click','right-click','drag','scroll'].includes(action))fail('invalid pointer action');
  const x=num(a,'x',undefined,-100000,100000),y=num(a,'y',undefined,-100000,100000);
  const x2=num(a,'x2',action==='drag'?undefined:x,-100000,100000),y2=num(a,'y2',action==='drag'?undefined:y,-100000,100000);
  const amount=num(a,'amount',0,-100,100);if(action==='scroll'&&!amount)fail('scroll amount must be nonzero');
  actionGuard('computer_pointer',a);
  const before=matchesWindow(a,await nativeState());coordinate(before,x,y);coordinate(before,x2,y2);
  const semantic=await handlers.computer_inspect({hwnd:before.hwnd});
  if(!a.fallback_reason||typeof a.fallback_reason!=='string')fail('fallback_reason must explain inaccessible canvas/UI; a failed selector alone is insufficient');
  await nativeState({action,x,y,x2,y2,amount,expected_hwnd:hwnd(before.hwnd),expected_pid:before.pid,expected_title:before.title,bounds:before.bounds},true);
  const after=matchesWindow({hwnd:before.hwnd},await nativeState());
  const observation=await handlers.computer_inspect({hwnd:after.hwnd});
  const verification=a.verify_selector?await handlers.computer_verify({hwnd:after.hwnd,selector:a.verify_selector,value:a.verify_value}):null;
  return {ok:true,backend:'windows-mouse-event',action,before,semantic,after,observation,verification,outcome_verified:!!verification};
};
const mutations=['computer_set_value','computer_invoke','computer_click','computer_hover','computer_drag','computer_scroll','computer_send_keys','computer_focus','computer_scroll_into_view','computer_touch','computer_pen'];
for(const name of mutations){
  const action=handlers[name];
  handlers[name]=async a=>{
    desktopTrusted();target(a);
    actionGuard(name,a);
    let before;
    if(name==='computer_focus'){
      const result=await handlers.computer_list_windows(a);const windows=Array.isArray(result)?result:result.windows;
      const candidates=Array.isArray(windows)?windows.filter(w=>(a.hwnd===undefined||hwnd(w.hwnd)===hwnd(a.hwnd))&&(!a.app||String(w.processName).replace(/\.exe$/i,'').toLowerCase()===a.app.replace(/\.exe$/i,'').toLowerCase())):[];
      if(candidates.length!==1)fail('focus target must resolve to exactly one window; use hwnd');
      before={hwnd:hwnd(candidates[0].hwnd),process:candidates[0].processName,title:candidates[0].title};
      if(a.expected_hwnd!==undefined&&hwnd(a.expected_hwnd)!==before.hwnd||a.expected_process&&a.expected_process!==before.process||a.expected_title!==undefined&&a.expected_title!==before.title)fail('focus target does not match expectations');
    }else before=matchesWindow(a,await nativeState());
    const pinned={...a,app:undefined,hwnd:hwnd(before.hwnd)};
    const endpoints=[a.from,a.to,a.at,a.to_point,...(name==='computer_pen'&&a.path?a.path.split(/\s+/):[])].filter(v=>v!==undefined);
    for(const v of endpoints)if(v.includes(',')){const [x,y]=point(v,'coordinate');coordinate(before,x,y);if(!a.fallback_reason||a.confirm!==true)fail('coordinate gestures require fallback_reason and explicit confirm:true');}
    const semantic=await handlers.computer_inspect({...pinned,selector:a.selector});
    actionGuard(name,a,semantic);
    if(name==='computer_send_keys'&&a.selector!==undefined){await handlers.computer_focus(pinned);delete pinned.selector;}
    if(name!=='computer_focus')matchesWindow({hwnd:before.hwnd,expected_title:before.title,expected_process:before.process},await nativeState());
    const result=await action(pinned);
    const after=matchesWindow({hwnd:before.hwnd},await nativeState());
    const observation=await handlers.computer_inspect({hwnd:after.hwnd});
    const verification=a.verify_selector?await handlers.computer_verify({hwnd:after.hwnd,selector:a.verify_selector,value:a.verify_value}):null;
    return {result,before,after,observation,verification,outcome_verified:!!verification};
  };
}
})();
