$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\test-runner-firewall.ps1')

# Model Windows cmdlets inside this script scope; never call NetSecurity or require elevation.
$script:model = @{}
function Test-Path { param($LiteralPath, $PathType) -not ($script:model.MissingSecond -and $LiteralPath -like '*slot-2*') }
function Get-NetFirewallRule {
    param($Name, $ErrorAction)
    if ($script:model.Rules.ContainsKey($Name)) { $script:model.Rules[$Name] }
}
function Get-NetFirewallApplicationFilter {
    param([Parameter(ValueFromPipeline)]$InputObject)
    process { [pscustomobject]@{Program=$InputObject.Program} }
}
function Get-NetFirewallPortFilter {
    param([Parameter(ValueFromPipeline)]$InputObject)
    process { [pscustomobject]@{Protocol=$InputObject.Protocol} }
}
function New-NetFirewallRule {
    param($Name,$Enabled,$Direction,$Action,$Profile,$Protocol,$Program,$DisplayName,$Description,$Group)
    $script:model.Writes.Add($Name)
    if ($script:model.FailSecond -and $Name -like '*Slot.2.*') { throw 'Simulated Windows write failure' }
    $script:model.Rules[$Name]=[pscustomobject]@{Enabled=$Enabled;Direction=$Direction;Action=$Action;Profile=6;Protocol=$Protocol;Program=$Program}
}
function Set-NetFirewallRule {
    param($Name,$Enabled,$Direction,$Action,$Profile,$Protocol,$Program)
    New-NetFirewallRule @PSBoundParameters
}
function Reset-Model {
    $script:model=@{Rules=@{};Writes=[Collections.Generic.List[string]]::new();MissingSecond=$false;FailSecond=$false}
}
function Assert-Model($Condition, $Message) { if (-not $Condition) { throw $Message } }

$root = 'C:\synthetic-campfire-runners'
Reset-Model
$script:model.MissingSecond=$true
$result=Set-CampfireTestRunnerFirewall $root
Assert-Model (-not $result.success -and $script:model.Writes.Count -eq 0) 'Missing second EXE changed a rule'

Reset-Model
$script:model.Rules['Campfire.TestSlot.2.UDP.Inbound']=[pscustomobject]@{Program='C:\different.exe'}
$result=Set-CampfireTestRunnerFirewall $root
Assert-Model (-not $result.success -and $script:model.Writes.Count -eq 0) 'Foreign second rule changed a rule'

Reset-Model
$script:model.FailSecond=$true
$result=Set-CampfireTestRunnerFirewall $root
Assert-Model (-not $result.success -and $result.applied_rules.Count -eq 1 -and $result.applied_rules[0] -eq 'Campfire.TestSlot.1.UDP.Inbound' -and $result.attempted_rules.Count -eq 2) 'Partial write was hidden'

Reset-Model
$result=Set-CampfireTestRunnerFirewall $root
Assert-Model ($result.success -and $result.rules.Count -eq 2 -and $result.applied_rules.Count -eq 2) 'Two valid rules were not applied'
$result=Set-CampfireTestRunnerFirewall $root
Assert-Model ($result.success -and $result.rules.Count -eq 2) 'Existing owned rules could not be updated'
'Firewall helper: five model scenarios passed; no Windows rules changed'
