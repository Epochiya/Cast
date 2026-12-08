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
    for ($try = 1; ; $try++) {
        Write-Host "fetching $name (try $try)"
        try {
            Invoke-WebRequest -Uri "$base/$name" -OutFile $dest -UseBasicParsing
            break
        } catch {
            if ($try -ge 5) { throw }
            Write-Host "  failed: $($_.Exception.Message); retrying in $(5 * $try) s"
            Start-Sleep -Seconds (5 * $try)
        }
    }
    $size = (Get-Item $dest).Length
    if ($size -ne $files[$name]) { throw "$name is $size bytes, expected $($files[$name])" }
}
