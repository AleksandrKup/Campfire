param([Parameter(Mandatory)][string]$DataDirectory)
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot '..\test-runner-build.ps1')
$root=Join-Path ([IO.Path]::GetFullPath($DataDirectory)) ('build-init-'+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $root -Force | Out-Null
$script:cleanCalls=[Collections.Generic.List[object]]::new()
function cargo { $script:cleanCalls.Add(@($args)); $global:LASTEXITCODE=0 }
Clear-CampfireTestPackage $root debug
if ($script:cleanCalls.Count) { throw 'Fresh target was cleaned before initialization' }
$fixtureOnlyTarget=Join-Path $root 'fixture-only-target'
New-Item -ItemType Directory -Path (Join-Path $fixtureOnlyTarget 'ui-fixtures\slot-1\DataCampfire') -Force | Out-Null
Clear-CampfireTestPackage $fixtureOnlyTarget debug
if ($script:cleanCalls.Count) { throw 'Fixture-only target was cleaned before initialization' }
$staleTarget=Join-Path $root 'stale-target'
New-Item -ItemType Directory -Path (Join-Path $staleTarget 'debug\.fingerprint\campfire-stale') -Force | Out-Null
$rejected=$false
try { Clear-CampfireTestPackage $staleTarget debug } catch { $rejected=$true }
if (-not $rejected -or $script:cleanCalls.Count) { throw 'Unmarked stale artifacts were accepted or cleaned' }
Set-Content -LiteralPath (Join-Path $root 'CACHEDIR.TAG') -Value 'Synthetic marker for command model only'
Clear-CampfireTestPackage $root debug
Clear-CampfireTestPackage $root release
if ($script:cleanCalls.Count -ne 2 -or $script:cleanCalls[0] -contains '--release' -or $script:cleanCalls[1] -notcontains '--release') { throw 'Initialized targets did not clean the selected package profile' }
if ($script:cleanCalls[1] -contains '--profile') { throw 'Release cleanup must not inherit the dev profile' }
Clear-CampfireTestPackage $root debug campfire-domain
if ($script:cleanCalls.Count -ne 3 -or $script:cleanCalls[0][2] -cne 'campfire' -or
    $script:cleanCalls[2][1] -cne '--package' -or $script:cleanCalls[2][2] -cne 'campfire-domain') {
    throw 'The selected library cleanup must target its own package'
}
foreach ($cleanup in @($script:cleanCalls[0], $script:cleanCalls[2])) {
    $profileIndex = [Array]::IndexOf($cleanup, '--profile')
    if ($profileIndex -lt 0 -or $profileIndex + 1 -ge $cleanup.Count -or
        $cleanup[$profileIndex + 1] -cne 'dev' -or $cleanup -contains '--release') {
        throw 'Debug cleanup must explicitly select dev for both the application and library'
    }
}
'Build initialization: six model scenarios passed; no Cargo process launched'
