function Set-CampfireTestRunnerFirewall([string]$RunnerRoot) {
    $appliedRules = [Collections.Generic.List[string]]::new()
    $attemptedRules = [Collections.Generic.List[string]]::new()
    $verified = [Collections.Generic.List[object]]::new()
    try {
        # Validate the entire plan before changing any Windows rule.
        $plan = @(
            foreach ($slot in 1, 2) {
                $program = Join-Path $RunnerRoot "slot-$slot\Campfire-test.exe"
                if (-not (Test-Path -LiteralPath $program -PathType Leaf)) { throw "Missing test executable for slot $slot" }
                $name = "Campfire.TestSlot.$slot.UDP.Inbound"
                $existing = Get-NetFirewallRule -Name $name -ErrorAction SilentlyContinue
                if ($existing) {
                    $filters = @($existing | Get-NetFirewallApplicationFilter)
                    if ($filters.Count -ne 1 -or $filters[0].Program -ne $program) {
                        throw "The firewall rule name belongs to another program: $name"
                    }
                }
                [pscustomobject]@{Slot=$slot;Name=$name;Program=$program;Exists=[bool]$existing}
            }
        )
        foreach ($entry in $plan) {
            $attemptedRules.Add($entry.Name)
            $parameters = @{Name=$entry.Name;Enabled='True';Direction='Inbound';Action='Allow';Profile=@('Private','Public');Protocol='UDP';Program=$entry.Program}
            if ($entry.Exists) {
                Set-NetFirewallRule @parameters | Out-Null
            } else {
                New-NetFirewallRule @parameters -DisplayName "Campfire test slot $($entry.Slot) (UDP)" -Description 'Inbound QUIC traffic for the permanent Campfire test executable.' -Group 'Campfire test runners' | Out-Null
            }
            $appliedRules.Add($entry.Name)
            $rule = Get-NetFirewallRule -Name $entry.Name
            $application = @($rule | Get-NetFirewallApplicationFilter)
            $port = @($rule | Get-NetFirewallPortFilter)
            if ($rule.Enabled -ne 'True' -or $rule.Action -ne 'Allow' -or $rule.Direction -ne 'Inbound' -or
                [int]$rule.Profile -ne 6 -or $application.Count -ne 1 -or $application[0].Program -ne $entry.Program -or
                $port.Count -ne 1 -or $port[0].Protocol -ne 'UDP') {
                throw "Firewall rule verification failed: $($entry.Name)"
            }
            $verified.Add([ordered]@{name=$entry.Name;program=$entry.Program;protocol='UDP';direction='Inbound';profiles=[string]$rule.Profile;enabled=$true})
        }
        [ordered]@{success=$true;rules=@($verified.ToArray());applied_rules=@($appliedRules.ToArray());attempted_rules=@($attemptedRules.ToArray())}
    } catch {
        # Include completed writes and the attempted operation; never hide partial state.
        [ordered]@{success=$false;error=$_.Exception.Message;rules=@($verified.ToArray());applied_rules=@($appliedRules.ToArray());attempted_rules=@($attemptedRules.ToArray())}
    }
}
