# Picks how release.yml signs, from which secrets exist, and prepares the tools.
# Writes CAST_SIGN_* to $GITHUB_ENV for sign.ps1 and `mode=<mode>` to $GITHUB_OUTPUT.
#
# Modes, first match wins (docs/SIGNING.md has the secret names and how to get each):
#   artifact  Azure Artifact Signing (formerly Trusted Signing): ARTIFACT_SIGNING_ENDPOINT,
#             ARTIFACT_SIGNING_ACCOUNT, ARTIFACT_SIGNING_PROFILE + AZURE_TENANT_ID,
#             AZURE_CLIENT_ID, AZURE_CLIENT_SECRET
#   keyvault  An OV/EV certificate whose key lives in Azure Key Vault (HSM): AZURE_KEY_VAULT_URL,
#             AZURE_KEY_VAULT_CERTIFICATE + the same three AZURE_* service-principal secrets
#   pfx       A .pfx file (self-signed test cert, or an older OV cert issued before the HSM rule):
#             WINDOWS_PFX_BASE64, WINDOWS_PFX_PASSWORD
#   none      No secrets: nothing is signed and the release is built exactly as before.
$ErrorActionPreference = 'Stop'

function Test-Vars([string[]]$names) {
    foreach ($n in $names) { if (-not [Environment]::GetEnvironmentVariable($n)) { return $false } }
    return $true
}
function Set-GhEnv([string]$name, [string]$value) { "$name=$value" >> $env:GITHUB_ENV }

$azure = @('AZURE_TENANT_ID', 'AZURE_CLIENT_ID', 'AZURE_CLIENT_SECRET')
$mode = 'none'
if (Test-Vars (@('ARTIFACT_SIGNING_ENDPOINT', 'ARTIFACT_SIGNING_ACCOUNT', 'ARTIFACT_SIGNING_PROFILE') + $azure)) { $mode = 'artifact' }
elseif (Test-Vars (@('AZURE_KEY_VAULT_URL', 'AZURE_KEY_VAULT_CERTIFICATE') + $azure)) { $mode = 'keyvault' }
elseif (Test-Vars @('WINDOWS_PFX_BASE64', 'WINDOWS_PFX_PASSWORD')) { $mode = 'pfx' }

# A half-configured mode is almost certainly a mistake: fail loudly instead of silently not signing.
$started = @('ARTIFACT_SIGNING_ENDPOINT', 'AZURE_KEY_VAULT_URL', 'WINDOWS_PFX_BASE64') |
    Where-Object { [Environment]::GetEnvironmentVariable($_) }
if ($mode -eq 'none' -and $started) {
    Write-Error "Signing secrets are incomplete ($($started -join ', ') set, others missing). See docs/SIGNING.md."
    exit 1
}

Set-GhEnv CAST_SIGN_MODE $mode
"mode=$mode" >> $env:GITHUB_OUTPUT
if ($mode -eq 'none') {
    Write-Host 'No signing secrets: building unsigned (SmartScreen will warn).'
    exit 0
}

$timestamp = if ($env:SIGN_TIMESTAMP_URL) { $env:SIGN_TIMESTAMP_URL }
             elseif ($mode -eq 'artifact') { 'http://timestamp.acs.microsoft.com' }
             else { 'http://timestamp.digicert.com' }
Set-GhEnv CAST_SIGN_TIMESTAMP $timestamp

$tools = Join-Path $env:RUNNER_TEMP 'cast-signing'
New-Item -ItemType Directory -Force $tools | Out-Null

if ($mode -ne 'keyvault') {
    # Newest x64 signtool from the Windows SDK on the runner.
    $signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
        Sort-Object { try { [version]$_.Directory.Parent.Name } catch { [version]'0.0' } } -Descending |
        Select-Object -First 1
    if (-not $signtool) { Write-Error 'signtool.exe not found (Windows SDK missing on the runner?)'; exit 1 }
    Set-GhEnv CAST_SIGNTOOL $signtool.FullName
    Write-Host "signtool: $($signtool.FullName)"
}

switch ($mode) {
    'artifact' {
        # SignTool plug-in from NuGet (Microsoft.ArtifactSigning.Client). Pin a version with the
        # ARTIFACT_SIGNING_CLIENT_VERSION repository variable; otherwise the latest is used.
        $ver = if ($env:ARTIFACT_SIGNING_CLIENT_VERSION) { "/$env:ARTIFACT_SIGNING_CLIENT_VERSION" } else { '' }
        $pkg = Join-Path $tools 'client.zip'
        Invoke-WebRequest "https://www.nuget.org/api/v2/package/Microsoft.ArtifactSigning.Client$ver" -OutFile $pkg
        Expand-Archive $pkg (Join-Path $tools 'client') -Force
        $dlib = Get-ChildItem (Join-Path $tools 'client') -Recurse -Filter Azure.CodeSigning.Dlib.dll |
            Where-Object { $_.FullName -match '\\x64\\' } | Select-Object -First 1
        if (-not $dlib) { Write-Error 'Azure.CodeSigning.Dlib.dll (x64) not found in Microsoft.ArtifactSigning.Client'; exit 1 }
        $metadata = Join-Path $tools 'metadata.json'
        [ordered]@{
            Endpoint               = $env:ARTIFACT_SIGNING_ENDPOINT
            CodeSigningAccountName = $env:ARTIFACT_SIGNING_ACCOUNT
            CertificateProfileName = $env:ARTIFACT_SIGNING_PROFILE
        } | ConvertTo-Json | Set-Content -Encoding utf8 $metadata
        Set-GhEnv CAST_SIGN_DLIB $dlib.FullName
        Set-GhEnv CAST_SIGN_METADATA $metadata
    }
    'keyvault' {
        dotnet tool install --global --version 7.0.1 AzureSignTool
        if ($LASTEXITCODE) { exit 1 }
    }
    'pfx' {
        $pfx = Join-Path $tools 'cert.pfx'
        [IO.File]::WriteAllBytes($pfx, [Convert]::FromBase64String($env:WINDOWS_PFX_BASE64))
        Set-GhEnv CAST_SIGN_PFX $pfx
    }
}
Write-Host "Signing mode: $mode (timestamp $timestamp)"
