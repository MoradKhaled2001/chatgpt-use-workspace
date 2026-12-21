param(
    [string]$Binary = (Join-Path $PSScriptRoot '..\target\release\chatgpt-use.exe'),
    [string]$Artifacts = (Join-Path $PSScriptRoot '..\target\mcp-smoke')
)
$ErrorActionPreference = 'Stop'
$Binary = (Resolve-Path -LiteralPath $Binary).Path
$Artifacts = [IO.Path]::GetFullPath($Artifacts)
$runDir = Join-Path $Artifacts ([Guid]::NewGuid().ToString('N'))
$workspace = Join-Path $runDir 'workspace'
$stateHome = Join-Path $runDir 'home'
$importRoot = Join-Path $runDir 'imports'
New-Item -ItemType Directory -Path $workspace,$stateHome,$importRoot -Force | Out-Null
$utf8 = New-Object Text.UTF8Encoding($false)
[IO.File]::WriteAllText((Join-Path $workspace 'file.txt'), "base`n", $utf8)
[IO.File]::WriteAllText((Join-Path $workspace 'AGENTS.md'), 'Run the fixture checks.', $utf8)

function Git-Fixture([string[]]$GitArgs) {
    $si = New-Object Diagnostics.ProcessStartInfo
    $si.FileName = 'git.exe'
    $si.Arguments = ($GitArgs -join ' ')
    $si.WorkingDirectory = $workspace
    $si.UseShellExecute = $false
    $si.CreateNoWindow = $true
    $si.RedirectStandardOutput = $true
    $si.RedirectStandardError = $true
    $si.EnvironmentVariables['GIT_CONFIG_GLOBAL'] = 'NUL'
    $si.EnvironmentVariables['GIT_CONFIG_NOSYSTEM'] = '1'
    $p = [Diagnostics.Process]::Start($si)
    $output = $p.StandardOutput.ReadToEnd()
    $errors = $p.StandardError.ReadToEnd()
    $p.WaitForExit()
    if ($p.ExitCode -ne 0) { throw "git fixture failed: $errors" }
    return $output
}
Git-Fixture -GitArgs @('init','-q') | Out-Null
Git-Fixture -GitArgs @('config','core.autocrlf','false') | Out-Null
[IO.File]::WriteAllText((Join-Path $workspace '.git/info/attributes'), '', $utf8)
Git-Fixture -GitArgs @('config','core.excludesFile','.git/info/exclude') | Out-Null
Git-Fixture -GitArgs @('config','core.attributesFile','.git/info/attributes') | Out-Null
Git-Fixture -GitArgs @('add','.') | Out-Null
Git-Fixture -GitArgs @('-c','user.name=Smoke','-c','user.email=smoke@example.invalid','-c','commit.gpgsign=false','-c','core.hooksPath=NUL','commit','-qm','baseline') | Out-Null
[IO.File]::WriteAllText((Join-Path $workspace 'file.txt'), "user staged`n", $utf8)
Git-Fixture -GitArgs @('add','file.txt') | Out-Null
[IO.File]::WriteAllText((Join-Path $workspace 'file.txt'), "user unstaged`n", $utf8)
$originalIndex = [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $workspace '.git\index')))
$token = [Guid]::NewGuid().ToString('N')
$servers = @()
$results = [Collections.Generic.List[string]]::new()

function Start-FixtureServer([string]$Profile, [string]$Permission = 'trusted') {
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
    $listener.Start()
    $port = $listener.LocalEndpoint.Port
    $listener.Stop()
    $si = New-Object Diagnostics.ProcessStartInfo
    $si.FileName = $Binary
    $si.Arguments = 'mcp --host 127.0.0.1 --port ' + $port + ' --profile ' + $Profile + ' --permission-mode ' + $Permission + ' --auth-mode token --token ' + $token + ' --cwd "' + $workspace + '" --allow-root "' + $importRoot + '"'
    $si.UseShellExecute = $false
    $si.CreateNoWindow = $true
    $si.RedirectStandardError = $true
    $si.RedirectStandardOutput = $true
    $si.EnvironmentVariables['USERPROFILE'] = $stateHome
    $si.EnvironmentVariables['HOME'] = $stateHome
    $si.EnvironmentVariables['GIT_CONFIG_GLOBAL'] = 'NUL'
    $si.EnvironmentVariables['GIT_CONFIG_NOSYSTEM'] = '1'
    $p = [Diagnostics.Process]::Start($si)
    # Drain both pipes continuously: a 4 KiB stderr pipe otherwise deadlocks the
    # MCP server during a long smoke test that logs every request.
    $errorTask=$p.StandardError.ReadToEndAsync()
    $outputTask=$p.StandardOutput.ReadToEndAsync()
    $server = @{ Process=$p; Url="http://127.0.0.1:$port/mcp"; Profile="$Profile-$Permission"; ErrorTask=$errorTask; OutputTask=$outputTask }
    $deadline = [DateTime]::UtcNow.AddSeconds(10)
    while ($true) {
        if ($p.HasExited) { throw $errorTask.GetAwaiter().GetResult() }
        try { Rpc $server 'initialize' @{} | Out-Null; break } catch {
            if ([DateTime]::UtcNow -ge $deadline) { $p.Kill(); throw }
            Start-Sleep -Milliseconds 100
        }
    }
    return $server
}

function Rpc($Server, [string]$Method, $Params) {
    $body = @{jsonrpc='2.0';id=1;method=$Method;params=$Params} | ConvertTo-Json -Depth 30 -Compress
    $r = Invoke-RestMethod -Uri $Server.Url -Method Post -Headers @{Authorization="Bearer $token"} -ContentType 'application/json; charset=utf-8' -Body ([Text.Encoding]::UTF8.GetBytes($body)) -TimeoutSec 20
    if ($r.error) { throw ($r.error | ConvertTo-Json -Compress) }
    return $r.result
}
function Tool($Server,[string]$Name,$Arguments) {
    $r = Rpc $Server 'tools/call' @{name=$Name;arguments=$Arguments}
    if ($r.isError) { throw "${Name}: $($r.content[0].text)" }
    return ($r.content[0].text | ConvertFrom-Json)
}
function Assert([bool]$Condition,[string]$Message) { if (-not $Condition) { throw $Message } }

try {
    $full=Start-FixtureServer 'full'; $servers += $full
    $names=(Rpc $full 'tools/list' @{}).tools.name
    $expected=@('workspace_context','project_instructions','apply_patch','start_process','read_process','write_process','kill_process','list_processes','create_checkpoint','list_checkpoints','rollback_checkpoint','delete_checkpoint')
    foreach ($name in $expected) { Assert ($names -contains $name) "missing tool $name" }
    $results.Add("tools/list: all 12 new tools, $($names.Count) total")
    $catalog=Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '..\src\tools\extended\catalog.json') | ConvertFrom-Json
    foreach ($entry in $catalog) { Assert ($names -contains $entry.name) "missing extension $($entry.name)" }
    $results.Add("tools/list: all $($catalog.Count) extension tools present")
    # Metadata-only orchestration checks: deliberately NEVER assign/start an AI worker.
    $single = Tool $full 'multi_agent_start' @{task='fixture default'}
    Assert ($single.total_agents -eq 1 -and $single.workers.Count -eq 0) 'single-agent default changed'
    $badCount = Rpc $full 'tools/call' @{name='multi_agent_start';arguments=@{task='fixture';total_agents=6}}
    Assert $badCount.isError 'agent count 6 was not rejected'
    $team = Tool $full 'multi_agent_start' @{task='offline metadata smoke';total_agents=3}
    Assert ($team.max_workers -eq 2) 'agent count must include manager'
    $one = Tool $full 'register_agent' @{name='A';role='fixture only'}
    $two = Tool $full 'register_agent' @{name='B';role='fixture only'}
    $extra = Rpc $full 'tools/call' @{name='register_agent';arguments=@{name='C';role='over capacity'}}
    Assert $extra.isError 'worker registration exceeded capacity'
    $firstTask = Tool $full 'create_task' @{title='A';description='metadata only'}
    $secondTask = Tool $full 'create_task' @{title='B';description='metadata only';depends_on=@($firstTask.task_id)}
    Tool $full 'send_agent_message' @{to=$one.agent_id;task_id=$firstTask.task_id;type='instruction';content='fixture, do not execute'} | Out-Null
    $inbox = @(Tool $full 'read_agent_messages' @{agent_id=$one.agent_id})
    Assert ($inbox.Count -eq 1 -and $inbox[0].from -eq 'manager') 'message routing failed'
    Assert (@(Tool $full 'agent_inbox' @{agent_id=$one.agent_id}).Count -eq 0) 'message read state failed'
    $teamStatus = Tool $full 'multi_agent_status' @{}
    Assert ($teamStatus.operation.total_agents -eq 3) 'structured team status failed'
    Tool $full 'multi_agent_cancel' @{} | Out-Null
    $results.Add('multi-agent MCP: default=1, maximum/capacity, task dependencies, messages, status and cancellation passed without AI/browser execution')
    $u=Tool $full 'begin_upload' @{path='binary.dat';size=4}
    Tool $full 'upload_chunk' @{upload_id=$u.upload_id;offset=0;data_base64='AAECAw=='} | Out-Null
    $meta=Tool $full 'finish_upload' @{upload_id=$u.upload_id}
    Assert ($meta.size -eq 4) 'upload size mismatch'
    $shared=Tool $full 'share_file' @{path='binary.dat'}
    $chunk=Tool $full 'read_shared_file' @{handle=$shared.handle;offset=0}
    Assert ($chunk.data_base64 -eq 'AAECAw==' -and $chunk.eof) 'binary export mismatch'
    Tool $full 'copy_file' @{source='binary.dat';destination=(Join-Path $importRoot 'copy.dat')} | Out-Null
    Assert ((Tool $full 'file_info' @{path=(Join-Path $importRoot 'copy.dat')}).inside_workspace -eq $false) 'allow-root not classified'
    Tool $full 'save_task_state' @{task_id='smoke';context=@{next='review'}} | Out-Null
    Assert ((Tool $full 'load_task_state' @{task_id='smoke'}).context.next -eq 'review') 'task state roundtrip failed'
    $results.Add('extension IPC: binary upload/export, external root copy, persisted task state passed')
    $ctx=Tool $full 'workspace_context' @{}
    Assert ($ctx.git.is_repository -and $ctx.agents_present) 'workspace context missing repository/instructions'
    Assert ((Tool $full 'project_instructions' @{path='file.txt'}).instructions.Count -eq 1) 'instruction discovery failed'
    $results.Add('workspace_context and project_instructions: passed')
    $cp=Tool $full 'create_checkpoint' @{label='smoke baseline'}
    $patch="*** Begin Patch`n*** Update File: file.txt`n@@`n-user unstaged`n+agent change`n*** Add File: new.txt`n+new file`n*** End Patch`n"
    Tool $full 'apply_patch' @{patch=$patch} | Out-Null
    Assert ([IO.File]::ReadAllText((Join-Path $workspace 'file.txt')) -eq "agent change`n") 'patch did not apply'
    Tool $full 'rollback_checkpoint' @{checkpoint_id=$cp.checkpoint_id} | Out-Null
    Assert ([IO.File]::ReadAllText((Join-Path $workspace 'file.txt')) -eq "user unstaged`n") 'rollback lost user content'
    Assert (-not (Test-Path -LiteralPath (Join-Path $workspace 'new.txt'))) 'rollback did not remove new file'
    Assert ([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $workspace '.git\index'))) -eq $originalIndex) 'rollback lost staged index'
    $results.Add('checkpoint -> multi-file patch -> rollback: user staged/unstaged content preserved')
    Assert ((Tool $full 'list_checkpoints' @{}).checkpoints.Count -eq 1) 'checkpoint listing failed'
    Tool $full 'delete_checkpoint' @{checkpoint_id=$cp.checkpoint_id} | Out-Null
    $p=Tool $full 'start_process' @{command="[Console]::WriteLine('ready'); [Console]::WriteLine([Console]::ReadLine()); [Console]::Error.WriteLine('stderr'); exit 7";label='smoke io'}
    Tool $full 'write_process' @{process_id=$p.process_id;data='stdin';newline=$true;close=$true} | Out-Null
    $cursor=0; $output=''; $errors=''; $deadline=[DateTime]::UtcNow.AddSeconds(10)
    do {
        $r=Tool $full 'read_process' @{process_id=$p.process_id;cursor=$cursor}
        $cursor=$r.next_cursor; $output+=$r.stdout; $errors+=$r.stderr
        Assert ([DateTime]::UtcNow -lt $deadline) 'process timeout'
        Start-Sleep -Milliseconds 30
    } while ($r.running -or -not $r.output_complete)
    Assert ($r.exit_code -eq 7 -and $output.Contains('stdin') -and $output.Contains('ready') -and $errors.Contains('stderr')) 'process I/O or exit status failed'
    $empty=Tool $full 'read_process' @{process_id=$p.process_id;cursor=$cursor}
    Assert ($empty.stdout -eq '' -and $empty.stderr -eq '') 'incremental read duplicated output'
    $p=Tool $full 'start_process' @{command='Start-Sleep -Seconds 60'}
    Assert ((Tool $full 'kill_process' @{process_id=$p.process_id}).running -eq $false) 'kill failed'
    Assert ((Tool $full 'list_processes' @{}).processes.Count -eq 2) 'list failed'
    $results.Add('process start/stdin/stdout/stderr/cursor/exit/kill/list: passed')
    $package=@{name='mcp-fixture';version='1.0.0';scripts=@{test='node -e "process.stdout.write(''fixture ok'')"'}} | ConvertTo-Json -Depth 4
    [IO.File]::WriteAllText((Join-Path $workspace 'package.json'), $package, $utf8)
    $build=Tool $full 'run_tests' @{}
    $cursor=0; $text=''; $deadline=[DateTime]::UtcNow.AddSeconds(15)
    do {
        $r=Tool $full 'read_workflow' @{process_id=$build.process_id;cursor=$cursor}
        $cursor=$r.next_cursor; $text+=$r.stdout
        Assert ([DateTime]::UtcNow -lt $deadline) 'workflow timeout'
        Start-Sleep -Milliseconds 30
    } while ($r.running -or -not $r.output_complete)
    Assert ($r.success -and $text.Contains('fixture ok')) 'Node managed test workflow failed'
    Tool $full 'create_branch' @{branch='fixture-feature'} | Out-Null
    Tool $full 'switch_branch' @{branch='fixture-feature'} | Out-Null
    $tree=Join-Path $importRoot 'worktree'
    Tool $full 'create_worktree' @{path=$tree;branch='fixture-isolated'} | Out-Null
    Assert ((Tool $full 'list_worktrees' @{}).porcelain.Contains('fixture-isolated')) 'worktree creation/list failed'
    Tool $full 'remove_worktree' @{path=$tree;confirm=$true} | Out-Null
    Assert (-not (Test-Path -LiteralPath $tree)) 'worktree removal failed'
    $results.Add('Node managed test workflow, branch switch, worktree create/list/remove: passed')
    $read=Start-FixtureServer 'read-only'; $servers += $read
    $readNames=(Rpc $read 'tools/list' @{}).tools.name
    foreach ($entry in $catalog) {
        Assert (($readNames -contains $entry.name) -eq $entry.read_only) "wrong profile for $($entry.name)"
        if (-not $entry.read_only) {
            $denied=Rpc $read 'tools/call' @{name=$entry.name;arguments=@{}}
            Assert $denied.isError "read-only permitted $($entry.name)"
        }
    }
    $results.Add("extension profiles: all $($catalog.Count) checked; read-only lists $($readNames.Count) total tools")
    $safe=Start-FixtureServer 'full' 'safe'; $servers += $safe
    $denied=Rpc $safe 'tools/call' @{name='open_page';arguments=@{url='http://127.0.0.1:1'}}
    Assert ($denied.isError -and $denied.content[0].text.Contains('requires trusted')) 'safe permission bypass'
    $denied=Rpc $full 'tools/call' @{name='begin_upload';arguments=@{path='x';size=1;unexpected='field'}}
    Assert $denied.isError 'schema accepted an unknown field'
    $results.Add('safe mode and strict extension schema: passed')
    foreach ($name in $expected | Where-Object { $_ -notin @('workspace_context','project_instructions') }) {
        Assert ($readNames -notcontains $name) "read-only advertises $name"
        $denied=Rpc $read 'tools/call' @{name=$name;arguments=@{}}
        Assert $denied.isError "read-only permitted $name"
    }
    $results.Add('read-only profile: every new mutating/process/checkpoint tool hidden and denied')
    New-Item -ItemType Junction -Path (Join-Path $workspace 'escape') -Target $stateHome | Out-Null
    $denied=Rpc $full 'tools/call' @{name='apply_patch';arguments=@{patch="*** Begin Patch`n*** Add File: escape/outside.txt`n+bad`n*** End Patch`n"}}
    Assert $denied.isError 'junction escape permitted'
    Assert (-not (Test-Path -LiteralPath (Join-Path $stateHome 'outside.txt'))) 'junction escape changed external file'
    $results.Add('Windows junction escape: rejected without external mutation')
    $p=Tool $full 'start_process' @{command='[Console]::WriteLine($PID); Start-Sleep -Seconds 60'}
    $deadline=[DateTime]::UtcNow.AddSeconds(10)
    do {
        $r=Tool $full 'read_process' @{process_id=$p.process_id}
        Start-Sleep -Milliseconds 30
        Assert ([DateTime]::UtcNow -lt $deadline) 'child PID timeout'
    } while (-not $r.stdout.Trim())
    $owned=Get-Process -Id ([int]$r.stdout.Trim())
    $worker=Get-Process -Id ([int](Tool $full 'resource_monitor' @{}).worker_pid)
    $full.Process.Kill(); $full.Process.WaitForExit()
    Assert ($owned.WaitForExit(5000)) 'server shutdown leaked managed process'
    Assert ($worker.WaitForExit(5000)) 'server shutdown leaked extension worker'
    $results.Add('Windows server termination: Job Object cleaned up managed child and extension worker')
    $results | Set-Content -LiteralPath (Join-Path $runDir 'results.txt') -Encoding UTF8
    $results
    "Artifacts: $runDir"
} finally {
    foreach ($s in $servers) {
        if (-not $s.Process.HasExited) { $s.Process.Kill(); $s.Process.WaitForExit() }
        $s.ErrorTask.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $runDir ($s.Profile+'.log')) -Encoding UTF8
        $s.Process.Dispose()
    }
}
