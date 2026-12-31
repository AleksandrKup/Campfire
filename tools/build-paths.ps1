# Cargo also emits the regular desktop binary when compiling integration tests.
# Keep both invocations on the same remapped dependency cache.
function Get-CampfireBuildPathMap {
    param([string]$ProjectDirectory, [string]$BuildTarget, [string]$BuildDirectory)

    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    $rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE '.rustup' }
    $roots = [ordered]@{
        builder = $env:USERPROFILE
        target = $BuildTarget
        campfire = $ProjectDirectory
        cargo = $cargoHome
        rustup = $rustupHome
        build = $BuildDirectory
        generated = $env:OUT_DIR
    }
    $map = [ordered]@{}
    foreach ($root in $roots.GetEnumerator()) {
        if ([string]::IsNullOrWhiteSpace($root.Value)) { continue }
        $path = [IO.Path]::GetFullPath($root.Value, $ProjectDirectory)
        if ($path -eq [IO.Path]::GetPathRoot($path)) { throw 'Cannot remap a drive root' }
        $path = $path.TrimEnd('\', '/')
        if ($map.Contains($path)) { continue }
        # rustc takes the last matching prefix. A checkout can itself be
        # inside the shared target, or contain the target on a fresh clone.
        $index = 0
        foreach ($existing in $map.Keys) {
            if ($existing.StartsWith($path + '\', [StringComparison]::OrdinalIgnoreCase)) { break }
            $index++
        }
        $map.Insert($index, $path, '/' + $root.Key)
    }
    $map
}

function Invoke-CampfireWindowsCargo {
    param([Collections.IDictionary]$PathMap, [string[]]$CargoArguments)

    $previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
    $previousCppTargets = $env:ForceImportBeforeCppTargets
    $previousInheritedTargets = $env:CampfirePreviousCppTargets
    try {
        $flags = @('-C', 'target-feature=+crt-static')
        if ($previousFlags) { $flags = @($previousFlags.Split([char]31)) }
        elseif ($env:RUSTFLAGS) { $flags = @($env:RUSTFLAGS.Split(' ', [StringSplitOptions]::RemoveEmptyEntries)) }
        foreach ($entry in $PathMap.GetEnumerator()) {
            $flags += "--remap-path-prefix=$($entry.Key)=$($entry.Value)"
        }
        $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
        $env:CampfirePreviousCppTargets = $previousCppTargets
        $env:ForceImportBeforeCppTargets = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../build_support/opus-diagnostics.targets'))
        cargo @CargoArguments
        if ($LASTEXITCODE) { throw 'Cargo compilation failed' }
    } finally {
        $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
        $env:ForceImportBeforeCppTargets = $previousCppTargets
        $env:CampfirePreviousCppTargets = $previousInheritedTargets
    }
}

function Assert-CampfirePortableContent {
    param([IO.Stream]$Stream, [string[]]$Directories)

    # One character per byte preserves UTF-16LE at odd offsets in PE sections.
    $binary = [Text.Encoding]::GetEncoding(28591)
    $patterns = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $overlap = 1024
    foreach ($path in ($Directories + @(':\Users\', ':\Documents and Settings\', ':\Codex\'))) {
        foreach ($form in @($path, $path.Replace('\', '/'), $path.Replace('\', '\\'))) {
            foreach ($encoding in @([Text.Encoding]::UTF8, [Text.Encoding]::Unicode)) {
                $pattern = $binary.GetString($encoding.GetBytes($form))
                [void]$patterns.Add($pattern)
                $overlap = [Math]::Max($overlap, $pattern.Length - 1)
            }
        }
    }
    $buffer = [byte[]]::new(1MB)
    $tail = ''
    $hasLocalPath = $false
    while (($count = $Stream.Read($buffer, 0, $buffer.Length)) -gt 0) {
        $block = $tail + $binary.GetString($buffer, 0, $count)
        # A local prefix may appear in the block before the Opus filename.
        # Give the native cache its existing single retry in that case too.
        if ($block -match 'opus[\\/](?:celt|silk|src)[\\/][\w.\\/-]+\.[ch]\x00') {
            Write-Error -ErrorId 'CampfireOpusSourcePath' -Message 'The native Opus library contains source paths' -ErrorAction Stop
        }
        if (-not $hasLocalPath) {
            foreach ($pattern in $patterns) {
                if ($block.IndexOf($pattern, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                    $hasLocalPath = $true
                    break
                }
            }
        }
        $tail = $block.Substring([Math]::Max(0, $block.Length - $overlap))
    }
    if ($hasLocalPath) { throw 'Campfire contains an absolute build path. Distribution and installation stopped.' }
}

function Copy-CampfirePortableExecutable {
    param([string]$Source, [string]$Destination, [string[]]$Directories, [string]$ExpectedHash)

    # Keep the source read-locked through the copy, including standalone installs.
    $stream = [IO.File]::OpenRead($Source)
    try {
        if (-not $stream.Length) { throw 'Empty Campfire executable' }
        Assert-CampfirePortableContent $stream $Directories
        $sourceHash = (Get-FileHash -LiteralPath $Source -Algorithm SHA256).Hash
        if ($ExpectedHash -and $sourceHash -ne $ExpectedHash) {
            throw 'The Campfire executable does not match the build manifest'
        }
        New-Item -ItemType Directory -Path (Split-Path -Parent $Destination) -Force | Out-Null
        Copy-Item -LiteralPath $Source -Destination $Destination -Force
        if ((Get-FileHash -LiteralPath $Destination -Algorithm SHA256).Hash -ne $sourceHash) {
            throw 'The copied Campfire executable does not match the verified source'
        }
    } finally {
        $stream.Dispose()
    }
}
