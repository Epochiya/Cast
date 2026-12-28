# Signs a draft release's setup for Cast's "Update now" button, on the maintainer's own PC: the secret key
# never goes to GitHub. Run it from the repo folder after the release workflow has made the draft, and
# before publishing (docs/RELEASING.md):
#   .\.github\release\sign-update.ps1 -Version 0.2.0 -KeyFile <path of cast-update.key>
param([Parameter(Mandatory)][string]$Version, [Parameter(Mandatory)][string]$KeyFile, [string]$Repo = 'Epochiya/Cast')
$ErrorActionPreference = 'Stop'
$name = "Cast-$Version-windows-x64-setup.exe"
$dir = Join-Path ([IO.Path]::GetTempPath()) "cast-sign-$Version"
if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
New-Item -ItemType Directory $dir | Out-Null

gh release download "v$Version" -R $Repo -D $dir -p $name -p SHA256SUMS.txt
if ($LASTEXITCODE) { throw 'download failed' }
$setup = Join-Path $dir $name
$sum = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
if (-not (Select-String -Path (Join-Path $dir 'SHA256SUMS.txt') -SimpleMatch "$sum  $name")) { throw 'the checksum does not match' }

.\ui\node_modules\.bin\tauri.cmd signer sign '--password=' -f $KeyFile $setup | Out-Null
if ($LASTEXITCODE -or -not (Test-Path "$setup.sig")) { throw 'signing failed' }

# Cast's own check judges it, with the public key that is built into the app.
$env:CAST_SETUP = $setup
$env:CAST_SETUP_VERSION = $Version
$result = cargo test --release -q -p cast-app -- --ignored release_setup_is_accepted | Out-String
if ($LASTEXITCODE -or $result -notmatch '1 passed') { throw "Cast would refuse this update:`n$result" }

gh release upload "v$Version" "$setup.sig" -R $Repo --clobber
if ($LASTEXITCODE) { throw 'upload failed' }
"Signed, accepted by Cast's own check, and added to the draft: $name.sig"
