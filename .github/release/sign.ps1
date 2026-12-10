# Signs one or more files with the mode sign-setup.ps1 chose (CAST_SIGN_MODE). release.yml calls
# it for the exes in the zip, and Tauri's bundler calls it (bundle.windows.signCommand) for what it
# packs into the installer and for the installer itself. With mode "none" or unset it does nothing.
param([Parameter(Mandatory, ValueFromRemainingArguments)][string[]]$Files)
$ErrorActionPreference = 'Stop'

$mode = if ($env:CAST_SIGN_MODE) { $env:CAST_SIGN_MODE } else { 'none' }
if ($mode -eq 'none') { Write-Host "sign: unsigned build, skipping $($Files -join ', ')"; exit 0 }

$ts = $env:CAST_SIGN_TIMESTAMP
foreach ($file in $Files) {
    switch ($mode) {
        'artifact' {
            $exe = $env:CAST_SIGNTOOL
            $argv = @('sign', '/v', '/fd', 'SHA256', '/tr', $ts, '/td', 'SHA256',
                      '/dlib', $env:CAST_SIGN_DLIB, '/dmdf', $env:CAST_SIGN_METADATA, $file)
        }
        'pfx' {
            $exe = $env:CAST_SIGNTOOL
            $argv = @('sign', '/v', '/fd', 'SHA256', '/tr', $ts, '/td', 'SHA256',
                      '/f', $env:CAST_SIGN_PFX, '/p', $env:WINDOWS_PFX_PASSWORD, $file)
        }
        'keyvault' {
            $exe = 'AzureSignTool'
            $argv = @('sign', '-kvu', $env:AZURE_KEY_VAULT_URL, '-kvc', $env:AZURE_KEY_VAULT_CERTIFICATE,
                      '-kvi', $env:AZURE_CLIENT_ID, '-kvs', $env:AZURE_CLIENT_SECRET, '-kvt', $env:AZURE_TENANT_ID,
                      '-fd', 'sha256', '-tr', $ts, '-td', 'sha256', '-v', $file)
        }
        default { Write-Error "unknown CAST_SIGN_MODE '$mode'"; exit 1 }
    }
    # Timestamp servers fail now and then: retry a few times.
    for ($try = 1; ; $try++) {
        & $exe @argv
        if ($LASTEXITCODE -eq 0) { break }
        if ($try -ge 3) { Write-Error "signing $file failed"; exit 1 }
        Write-Host "sign: attempt $try failed for $file; retrying in $(10 * $try) s"
        Start-Sleep -Seconds (10 * $try)
    }
    $sig = Get-AuthenticodeSignature $file
    Write-Host "sign: $file -> $($sig.Status) ($($sig.SignerCertificate.Subject))"
}
