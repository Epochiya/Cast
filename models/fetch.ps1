# Download the DeepFilterNet models into this folder (pinned commit, official repo).
$ErrorActionPreference = 'Stop'
$rev = '7b14b895fe7fc42cab72b4a4c1e49c982bd6404b'
$base = "https://github.com/Rikorose/DeepFilterNet/raw/$rev/models"
$files = @{
    'DeepFilterNet3_ll_onnx.tar.gz' = 36359660
    'DeepFilterNet3_onnx.tar.gz'    = 7983136
}
foreach ($name in $files.Keys) {
    $dest = Join-Path $PSScriptRoot $name
    if ((Test-Path $dest) -and (Get-Item $dest).Length -eq $files[$name]) { Write-Host "have $name"; continue }
    Write-Host "fetching $name"
    Invoke-WebRequest -Uri "$base/$name" -OutFile $dest -UseBasicParsing
    $size = (Get-Item $dest).Length
    if ($size -ne $files[$name]) { throw "$name is $size bytes, expected $($files[$name])" }
}
