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
    $verified = @(
        foreach ($slot in 1, 2) {
            $program = Join-Path $runnerRoot "slot-$slot\Campfire-test.exe"
            if (-not (Test-Path -LiteralPath $program -PathType Leaf)) { throw "Missing test executable for slot $slot" }
            $name = "Campfire.TestSlot.$slot.UDP.Inbound"
            $existing = Get-NetFirewallRule -Name $name -ErrorAction SilentlyContinue
            if ($existing) {
                $filters = @($existing | Get-NetFirewallApplicationFilter)
                if ($filters.Count -ne 1 -or $filters[0].Program -ne $program) {
                    throw "The firewall rule name belongs to another program: $name"
                }
                Set-NetFirewallRule -Name $name -Enabled True -Direction Inbound -Action Allow -Profile Private,Public -Protocol UDP -Program $program | Out-Null
            } else {
                New-NetFirewallRule -Name $name -DisplayName "Campfire test slot $slot (UDP)" -Description 'Inbound QUIC traffic for the permanent Campfire test executable.' -Group 'Campfire test runners' -Direction Inbound -Action Allow -Enabled True -Profile Private,Public -Protocol UDP -Program $program | Out-Null
            }
            $rule = Get-NetFirewallRule -Name $name
            $application = @($rule | Get-NetFirewallApplicationFilter)
            $port = @($rule | Get-NetFirewallPortFilter)
            if ($rule.Enabled -ne 'True' -or $rule.Action -ne 'Allow' -or $rule.Direction -ne 'Inbound' -or $application.Count -ne 1 -or $application[0].Program -ne $program -or $port.Count -ne 1 -or $port[0].Protocol -ne 'UDP') {
                throw "Firewall rule verification failed: $name"
            }
            [ordered]@{name=$name;program=$program;protocol='UDP';direction='Inbound';profiles=[string]$rule.Profile;enabled=$true}
        }
    )
    $result = [ordered]@{success=$true;rules=$verified}
} catch {
    $result = [ordered]@{success=$false;error=$_.Exception.Message}
    [IO.File]::WriteAllText($resultPath, ($result | ConvertTo-Json -Depth 5), [Text.UTF8Encoding]::new($false))
    throw
}
[IO.File]::WriteAllText($resultPath, ($result | ConvertTo-Json -Depth 5), [Text.UTF8Encoding]::new($false))
$result | ConvertTo-Json -Depth 5
