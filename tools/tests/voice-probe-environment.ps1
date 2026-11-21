$ErrorActionPreference = 'Stop'
$sourcePath = Join-Path $PSScriptRoot '..\run-voice-probe.ps1'
$tokens = $null
$parseErrors = $null
$syntax = [Management.Automation.Language.Parser]::ParseFile(
    $sourcePath, [ref]$tokens, [ref]$parseErrors
)
if ($parseErrors.Count) { throw 'The voice probe launcher has syntax errors' }
$cleanupBlocks = @($syntax.FindAll({
    param($node)
    $node -is [Management.Automation.Language.TryStatementAst] -and $null -ne $node.Finally
}, $true))
if ($cleanupBlocks.Count -ne 1) { throw 'Expected one launcher cleanup block' }
# Execute the actual finally block without building an EXE or opening audio.
$cleanup = [scriptblock]::Create((@(
    $cleanupBlocks[0].Finally.Statements | ForEach-Object { $_.Extent.Text }
) -join [Environment]::NewLine))
$variableNames = @(
    'CAMPFIRE_PROBE_ROLE', 'CAMPFIRE_PROBE_RUN', 'CAMPFIRE_PROBE_SETTINGS',
    'CAMPFIRE_PROBE_NETWORK_MODE', 'CAMPFIRE_PROBE_REVISION'
)
$originalEnvironment = @{}
foreach ($variableName in $variableNames) {
    $originalEnvironment[$variableName] = [Environment]::GetEnvironmentVariable($variableName, 'Process')
}
$assertions = 0
try {
    foreach ($state in 'absent', 'empty', 'set') {
        $previous = @{}
        foreach ($variableName in $variableNames) {
            switch ($state) {
                'absent' { Remove-Item -LiteralPath "Env:$variableName" -ErrorAction SilentlyContinue }
                'empty' { [Environment]::SetEnvironmentVariable($variableName, '', 'Process') }
                'set' { [Environment]::SetEnvironmentVariable($variableName, "previous-$variableName", 'Process') }
            }
            $previous[$variableName] = [Environment]::GetEnvironmentVariable($variableName, 'Process')
            [Environment]::SetEnvironmentVariable($variableName, 'active-probe-value', 'Process')
        }
        & $cleanup
        foreach ($variableName in $variableNames) {
            $actual = [Environment]::GetEnvironmentVariable($variableName, 'Process')
            if ($actual -cne $previous[$variableName]) {
                throw "The launcher did not restore $state state for $variableName"
            }
            $assertions++
        }
    }
} finally {
    foreach ($variableName in $variableNames) {
        $value = $originalEnvironment[$variableName]
        if ($null -eq $value) {
            [Environment]::SetEnvironmentVariable($variableName, [NullString]::Value, 'Process')
        } else {
            [Environment]::SetEnvironmentVariable($variableName, $value, 'Process')
        }
    }
}
Write-Output "PASS: $assertions voice probe environment restoration assertions"
