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

# The command model exercises ownership decisions without compiling or launching
# anything. A legacy marker is kept readable by older checked-out scripts.
$stampPath = Join-Path $root 'campfire-test-source.json'
$revisionA = 'a' * 40
$revisionB = 'b' * 40
function Read-OwnerStamp { Get-Content -LiteralPath $stampPath -Raw | ConvertFrom-Json }
function Invoke-OwnerTransition([string]$Project, [string]$Revision, [string]$Profile, [string]$Kind, [bool]$ExpectClean) {
    $stamp = $null
    if (Test-Path -LiteralPath $stampPath) {
        try { $stamp = Read-OwnerStamp } catch { $stamp = $null }
    }
    $owner = Get-CampfireTestPackageOwner $stamp $Profile
    $before = $script:cleanCalls.Count
    if ($null -eq $owner -or $owner.project -ne $Project) { Clear-CampfireTestPackage $root $Profile }
    if (($script:cleanCalls.Count -gt $before) -ne $ExpectClean) { throw "Unexpected cleanup for $Project/$Profile/$Kind" }
    Set-CampfireTestPackageOwner $stampPath $Project $Revision $Profile $Kind
    $updated = Read-OwnerStamp
    $owner = Get-CampfireTestPackageOwner $updated $Profile
    if ($owner.project -cne $Project -or $owner.head -cne $Revision -or $owner.kind -cne $Kind -or
        $updated.schema_version -ne 2 -or $updated.project -cne $Project -or
        $updated.head -cne $Revision -or $updated.profile -cne $Profile -or $updated.kind -cne $Kind) {
        throw 'Owner or backward-compatible last-operation fields were not updated'
    }
}
Invoke-OwnerTransition 'checkout-A' $revisionA release libtest $true
Invoke-OwnerTransition 'checkout-A' $revisionB release release-bin $false
Invoke-OwnerTransition 'checkout-A' $revisionB debug libtest $true
Invoke-OwnerTransition 'checkout-A' $revisionB release iced-fixture $false
Invoke-OwnerTransition 'checkout-A' $revisionB debug libtest $false
Invoke-OwnerTransition 'checkout-B' $revisionB debug libtest $true
if ((Get-CampfireTestPackageOwner (Read-OwnerStamp) release).project -cne 'checkout-A') {
    throw 'Changing debug ownership incorrectly blessed the old release artifacts'
}
Invoke-OwnerTransition 'checkout-B' $revisionB release libtest $true
Invoke-OwnerTransition 'checkout-B' $revisionA release libtest $false

# Older release builds omitted kind. They own only the named profile, and their
# valid owner survives migration when the other profile is built next.
$legacy = @{project='legacy-checkout';head=$revisionA;profile='release'}
if ($null -eq (Get-CampfireTestPackageOwner $legacy release) -or
    $null -ne (Get-CampfireTestPackageOwner $legacy debug)) { throw 'Legacy profile isolation failed' }
[IO.File]::WriteAllText($stampPath, ($legacy | ConvertTo-Json))
Set-CampfireTestPackageOwner $stampPath 'checkout-B' $revisionB debug libtest
$migrated = Read-OwnerStamp
if ((Get-CampfireTestPackageOwner $migrated release).project -cne 'legacy-checkout' -or
    (Get-CampfireTestPackageOwner $migrated release).kind -cne 'release-bin' -or
    (Get-CampfireTestPackageOwner $migrated debug).project -cne 'checkout-B') { throw 'Legacy owner was lost during migration' }
$legacy.schema_version = 1
if ($null -eq (Get-CampfireTestPackageOwner $legacy release)) { throw 'Supported legacy schema was rejected' }

# Reject malformed or unknown formats even if their last-operation fields look
# plausible; otherwise a damaged v2 marker could silently become a legacy one.
$validOwner = @{project='checkout-A';head=$revisionA;kind='libtest'}
foreach ($invalid in @(
    $null, 'not an object', @{},
    @{schema_version=3;project='checkout-A';head=$revisionA;profile='release'},
    @{schema_version='2';owners=@{release=$validOwner}},
    @{schema_version=2;owners='broken';project='checkout-A';head=$revisionA;profile='release'},
    @{schema_version=2;owners=@{release=@{project='checkout-A';head=$revisionA}}},
    @{schema_version=2;owners=@{release=@{project='checkout-A';head='not a revision';kind='libtest'}}},
    @{project='checkout-A';head=$revisionA;profile='release';kind='unknown'}
)) {
    if ($null -ne (Get-CampfireTestPackageOwner $invalid release)) { throw 'Malformed owner was accepted' }
}
[IO.File]::WriteAllText($stampPath, 'interrupted JSON')
Invoke-OwnerTransition 'checkout-B' $revisionB debug libtest $true
if ($null -ne (Get-CampfireTestPackageOwner (Read-OwnerStamp) release)) { throw 'Corrupt marker retained an unverified owner' }
Set-CampfireTestPackageOwner $stampPath 'exported-source' $null release release-bin
if ($null -ne (Get-CampfireTestPackageOwner (Read-OwnerStamp) release) -or
    (Get-CampfireTestPackageOwner (Read-OwnerStamp) debug).project -cne 'checkout-B') {
    throw 'Unsigned source archive became a verified owner or erased the other profile'
}
if (@(Get-ChildItem -LiteralPath $root -Filter '*.tmp').Count) { throw 'Atomic owner update left temporary files' }
'Package owners: HEAD/kind reuse, profile isolation, cross-checkout cleanup, legacy migration and corrupt markers passed; no Cargo process launched'
