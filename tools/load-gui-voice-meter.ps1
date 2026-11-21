function Import-CampfireVoiceMeterType {
    param(
        [Parameter(Mandatory)][string[]]$Source,
        [string]$ClassName = 'CampfireGuiVoice'
    )

    $template = @(
        foreach ($definition in $Source) {
            "namespace __CampfireVoiceMeterScope__ {`n$definition`n}"
        }
    ) -join "`n"
    $sha256 = [Security.Cryptography.SHA256]::Create()
    try {
        $fingerprint = [BitConverter]::ToString(
            $sha256.ComputeHash([Text.Encoding]::UTF8.GetBytes($template))
        ).Replace('-', '')
    } finally {
        $sha256.Dispose()
    }

    $namespace = 'CampfireVoiceMeter_' + $fingerprint
    $qualifiedName = "$namespace.$ClassName"
    $loadedType = $qualifiedName -as [type]
    if (!$loadedType) {
        Add-Type -TypeDefinition $template.Replace('__CampfireVoiceMeterScope__', $namespace) -ErrorAction Stop
        $loadedType = $qualifiedName -as [type]
        if (!$loadedType) { throw "Compiled voice meter type unavailable: $qualifiedName" }
    }
    return $loadedType
}
