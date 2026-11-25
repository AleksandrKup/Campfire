param([Parameter(Mandatory)][string]$DataDirectory)
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot '..\test-runner-build.ps1')
$root=Join-Path ([IO.Path]::GetFullPath($DataDirectory)) ('build-init-'+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $root -Force | Out-Null
$script:cleanCalls=[Collections.Generic.List[object]]::new()
function cargo { $script:cleanCalls.Add(@($args)); $global:LASTEXITCODE=0 }
Clear-CampfireTestPackage $root debug
if ($script:cleanCalls.Count) { throw 'Fresh target was cleaned before initialization' }
New-Item -ItemType Directory -Path (Join-Path $root 'ui-fixtures\slot-1\DataCampfire') -Force | Out-Null
Clear-CampfireTestPackage $root debug
if ($script:cleanCalls.Count) { throw 'Fixture-only target was cleaned before initialization' }
New-Item -ItemType Directory -Path (Join-Path $root 'debug\.fingerprint\campfire-stale') -Force | Out-Null
$rejected=$false
try { Clear-CampfireTestPackage $root debug } catch { $rejected=$true }
if (-not $rejected -or $script:cleanCalls.Count) { throw 'Unmarked stale artifacts were accepted or cleaned' }
Set-Content -LiteralPath (Join-Path $root 'CACHEDIR.TAG') -Value 'Synthetic marker for command model only'
Clear-CampfireTestPackage $root debug
Clear-CampfireTestPackage $root release
if ($script:cleanCalls.Count -ne 2 -or $script:cleanCalls[0] -contains '--release' -or $script:cleanCalls[1] -notcontains '--release') { throw 'Initialized targets did not clean the selected package profile' }
Clear-CampfireTestPackage $root debug campfire-domain
if ($script:cleanCalls.Count -ne 3 -or $script:cleanCalls[0][2] -cne 'campfire' -or
    $script:cleanCalls[2][1] -cne '--package' -or $script:cleanCalls[2][2] -cne 'campfire-domain') {
    throw 'The selected library cleanup must target its own package'
}
'Build initialization: six model scenarios passed; no Cargo process launched'
