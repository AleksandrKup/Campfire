param([Parameter(Mandatory)][string]$DataDirectory)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '../test-suites.ps1')
$root = Join-Path ([IO.Path]::GetFullPath($DataDirectory)) ('test-suites-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $root -Force | Out-Null
$plan = Join-Path $root 'quick.json'
function Reject([scriptblock]$Action) {
    $rejected = $false
    try { & $Action } catch { $rejected = $true }
    if (-not $rejected) { throw 'An invalid test selection or result was accepted' }
}
foreach ($invalid in @('{"tests":[]}', '{"tests":"a::b"}', '{"tests":["a::b","a::b"]}', '{"tests":["--ignored"]}')) {
    [IO.File]::WriteAllText($plan, $invalid)
    Reject { Get-CampfireQuickTests $plan }
}
$quick = @(Get-CampfireQuickTests (Join-Path $PSScriptRoot '../quick-tests.json'))
$listing = @($quick | ForEach-Object { "${_}: test" })
Assert-CampfireExactTests (@('--exact') + $quick + @('--test-threads', '2')) $listing
Reject { Assert-CampfireExactTests (@('--exact') + $quick) $listing[1..($listing.Count - 1)] }
Assert-CampfireTestResult "test result: ok. $($quick.Count) passed; 0 failed; 0 ignored;" $quick.Count
Reject { Assert-CampfireTestResult "test result: ok. $($quick.Count - 1) passed; 0 failed; 1 ignored;" $quick.Count }
Reject { Assert-CampfireTestResult 'test result: ok. 0 passed; 0 failed; 0 ignored;' }
Assert-CampfireTestResult '24 tests, 0 benchmarks'
'Test selection guards passed; no Cargo or application process launched.'
