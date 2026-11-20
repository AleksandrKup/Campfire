param(
    [Parameter(Mandatory)][string]$TestRunnerRoot
)
$ErrorActionPreference = 'Stop'
$runnerRoot = [IO.Path]::GetFullPath($TestRunnerRoot)
$settings = Join-Path $runnerRoot 'slot-1\DataCampfire\Settings'
$resultPath = Join-Path $settings 'firewall-result.json'
New-Item -ItemType Directory -Path $settings -Force | Out-Null
try {
    $principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'Administrator permission is required to create the two firewall rules.'
    }
    . (Join-Path $PSScriptRoot 'test-runner-firewall.ps1')
    $result = Set-CampfireTestRunnerFirewall $runnerRoot
} catch {
    $result = [ordered]@{success=$false;error=$_.Exception.Message;rules=@();applied_rules=@();attempted_rules=@()}
}
[IO.File]::WriteAllText($resultPath, ($result | ConvertTo-Json -Depth 5), [Text.UTF8Encoding]::new($false))
if (-not $result.success) { throw "$($result.error); inspect $resultPath for applied and attempted rules" }
$result | ConvertTo-Json -Depth 5
