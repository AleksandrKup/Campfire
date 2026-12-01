param()

$ErrorActionPreference = 'Stop'
$repository = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $repository
try {
    $status = git status --porcelain --untracked-files=no
    if ($LASTEXITCODE -ne 0 -or $status) { throw 'This check needs clean tracked files; no files were changed' }
    function Build-State([string]$Label, [bool]$ExpectedModified) {
        $messages = @(cargo build --locked --package campfire --bin campfire --message-format=json-render-diagnostics)
        if ($LASTEXITCODE -ne 0) { throw 'Incremental build failed' }
        $parsed = @($messages | ForEach-Object { $_ | ConvertFrom-Json })
        $application = @($parsed | Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'campfire' -and $_.executable })
        if ($application.Count -ne 1) { throw 'Application artifact unavailable' }
        $script = @($parsed | Where-Object { $_.reason -eq 'build-script-executed' -and $_.package_id -eq $application[0].package_id })
        if ($script.Count -ne 1) { throw 'Build manifest unavailable' }
        $manifest = Get-Content -LiteralPath (Join-Path $script[0].out_dir 'build-manifest.json') -Raw | ConvertFrom-Json
        if ($null -eq $manifest.modified_checkout -or $manifest.modified_checkout -ne $ExpectedModified) {
            throw "Stale source state for $Label"
        }
        [ordered]@{scenario=$Label;modified_checkout=$manifest.modified_checkout;revision=$manifest.git_revision;artifact_fresh=$application[0].fresh}
    }
    $runs = @(
        Build-State 'clean' $false
        foreach ($relative in @('tools/rust-version.txt','README.md')) {
            $path = Join-Path $repository $relative
            $original = [IO.File]::ReadAllBytes($path)
            try {
                $changed = [byte[]]::new($original.Length + 1)
                [Array]::Copy($original,$changed,$original.Length)
                $changed[$changed.Length-1] = 10
                [IO.File]::WriteAllBytes($path,$changed)
                Build-State "$relative changed" $true
            } finally {
                [IO.File]::WriteAllBytes($path,$original)
            }
            Build-State "$relative restored" $false
        }
        $untracked = Join-Path $repository ('.provenance-untracked-' + [Guid]::NewGuid().ToString('N') + '.txt')
        try {
            [IO.File]::WriteAllText($untracked,'Synthetic untracked file; outside the declared modification scope')
            Build-State 'untracked file excluded by declared scope' $false
        } finally {
            if (Test-Path -LiteralPath $untracked) { Remove-Item -LiteralPath $untracked }
        }
    )
    $directory = Join-Path $repository 'target/provenance'
    New-Item -ItemType Directory -Path $directory -Force | Out-Null
    $path = Join-Path $directory 'incremental-state.json'
    [IO.File]::WriteAllText($path, (@{schema_version=1;runs=$runs}|ConvertTo-Json -Depth 6), [Text.UTF8Encoding]::new($false))
    Write-Output $path
} finally {
    Pop-Location
}
