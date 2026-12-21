#requires -Version 7.0
param(
 [ValidateSet('Check','Install','Undo')][string]$Action='Check',
 [ValidatePattern('^[a-zA-Z0-9_-]{1,32}$')][string]$Profile,
 [string]$ConfigDir=$(if($env:CLAUDE_CONFIG_DIR){$env:CLAUDE_CONFIG_DIR}else{Join-Path $HOME '.claude'}),
 [switch]$StatusLine
)
$ErrorActionPreference='Stop'
$exe=Join-Path $PSScriptRoot 'Perch.exe'
if(!(Test-Path -LiteralPath $exe -PathType Leaf)){throw 'Place Setup-Perch.ps1 next to Perch.exe.'}
$file=Join-Path $ConfigDir 'settings.json'
$backup="$file.perch-backup"
$stamp="$file.perch-sha256"
$exists=Test-Path -LiteralPath $file
$hash=if($exists){(Get-FileHash -LiteralPath $file).Hash}else{'missing'}
if($Action -eq 'Undo'){
 if(!(Test-Path -LiteralPath $stamp) -or $hash -ne (Get-Content -LiteralPath $stamp -Raw).Trim()){throw 'Settings changed or no backup. Review manually.'}
 if(!(Test-Path -LiteralPath $backup)){throw 'Backup missing.'}
 [IO.File]::Move($backup,$file,$true)
 Remove-Item -LiteralPath $stamp
 Write-Output 'Original settings restored.'
 return
}
$config=if($exists){Get-Content -LiteralPath $file -Raw |ConvertFrom-Json -AsHashtable}else{@{}}
if($config -isnot [Collections.IDictionary]){throw 'Expected a JSON object.'}
if(!$config.Contains('hooks')){$config['hooks']=@{}}
if($config.hooks -isnot [Collections.IDictionary]){throw 'Unexpected hooks format.'}
$base='"'+$exe.Replace('\','/')+'"'
if($base -match '[$%!\x60]'){throw 'Use a simple path without shell expansion characters.'}
$suffix=if($Profile){" --profile $Profile"}else{''}
$cmd="$base --hook$suffix"
$changes=0
foreach($event in @('UserPromptSubmit','PreToolUse','PostToolUse','PermissionRequest','Notification','Stop','SessionEnd')){
 $prev=@($config.hooks[$event]|Where-Object {$_ -ne $null})
 $seen=@($prev|ForEach-Object {$_.hooks}|Where-Object {$_.command -match '(?i)perch\.exe"?\s+--hook'})
 if($seen.Count){
  if($seen.Count -ne 1 -or $seen[0].command.Replace('\','/') -ne $cmd){throw "Existing Perch hook differs at $event. Review manually."}
  continue
 }
 $row=@{hooks=@(@{type='command';command=$cmd;timeout=5})}
 if($event -in 'PreToolUse','PostToolUse','PermissionRequest'){$row.matcher='*'}
 $config.hooks[$event]=$prev+@($row)
 $changes++
}
if($StatusLine){
 if(!$config.Contains('statusLine')){$config.statusLine=@{type='command';command="$base --status$suffix";padding=0};$changes++}
 elseif($config.statusLine.command -ne "$base --status$suffix"){Write-Warning 'Existing statusLine preserved.'}
}
Write-Output "$file — $changes additions proposed."
if($Action -eq 'Check' -or !$changes){return}
if(Test-Path -LiteralPath $backup){throw 'An installation backup already exists. Review or undo it first.'}
[IO.Directory]::CreateDirectory($ConfigDir)|Out-Null
$tmp=Join-Path $ConfigDir ([IO.Path]::GetRandomFileName())
try{
 $config | ConvertTo-Json -Depth 100 -WarningAction Stop | Set-Content -LiteralPath $tmp -Encoding utf8NoBOM
 $newHash=(Get-FileHash -LiteralPath $tmp).Hash
 if($exists){
  if((Get-FileHash -LiteralPath $file).Hash -ne $hash){throw 'Settings changed.'}
  [IO.File]::Replace($tmp,$file,$backup)
 }else{
  [IO.File]::WriteAllText($backup,'{}')
  [IO.File]::Move($tmp,$file)
 }
 Set-Content -LiteralPath $stamp -Value $newHash
 Write-Output 'Installed. Restart Claude Code for settings to take effect.'
}finally{if(Test-Path -LiteralPath $tmp){Remove-Item -LiteralPath $tmp}}
