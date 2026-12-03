function Get-CampfireQuickTests([string]$Path) {
    $plan = Get-Content -LiteralPath $Path -Raw | ConvertFrom-Json
    if ($plan.tests -isnot [array]) { throw 'Quick suite must contain a list of test names' }
    $names = @($plan.tests)
    if (-not $names.Count -or @($names | Select-Object -Unique).Count -ne $names.Count) {
        throw 'Quick suite must contain a nonempty list without duplicates'
    }
    foreach ($name in $names) {
        if ($name -isnot [string] -or $name -cnotmatch '^[A-Za-z0-9_]+(?:::[A-Za-z0-9_]+)+$') {
            throw 'Quick suite contains an invalid test name'
        }
    }
    return $names
}

function Assert-CampfireExactTests([string[]]$Arguments, [string[]]$Listing) {
    if ($Arguments -notcontains '--exact') { return }
    $names = @()
    $takesValue = @('--test-threads', '--skip', '--format', '--color', '--logfile', '--shuffle-seed')
    for ($index = 0; $index -lt $Arguments.Count; $index++) {
        $argument = $Arguments[$index]
        if ($argument -in $takesValue) { $index++; continue }
        if (-not $argument.StartsWith('-')) { $names += $argument }
    }
    if (-not $names.Count) { throw 'An exact selection needs at least one test name' }
    foreach ($name in $names) {
        if ($Listing -cnotcontains "${name}: test") {
            throw "The selected exact test is absent from the copied executable: $name"
        }
    }
}

function Assert-CampfireTestResult([string]$Output, [int]$ExpectedCount = 0) {
    $result = [regex]::Match($Output, 'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored;')
    if ($ExpectedCount -gt 0) {
        if (-not $result.Success -or [int]$result.Groups[1].Value -ne $ExpectedCount -or
            [int]$result.Groups[2].Value -ne 0 -or [int]$result.Groups[3].Value -ne 0) {
            throw "Quick suite did not execute all $ExpectedCount checks"
        }
    } elseif ($result.Success -and [int]$result.Groups[1].Value -eq 0) {
        throw 'No test executed; this is not a successful verification'
    }
}
